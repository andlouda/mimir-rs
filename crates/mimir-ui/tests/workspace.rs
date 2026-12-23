//! The workspace: panes in splits, wired to the core. The core here is a
//! stand-in that records requests and answers at once; events are handed to
//! the workspace the way the real core's events are.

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
    panes_opened: Cell<u64>,
    paste_needs_confirmation: Cell<bool>,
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
    /// Whether the core keeps a way that is to be removed, because too few
    /// would be left.
    too_few_ways: Cell<bool>,
    /// What the core finds in the file of the old Mimir: the profiles it
    /// takes over, or why it takes none.
    old_profiles: RefCell<Option<Result<Vec<SshProfile>, String>>>,
    /// What the core says about the known hosts of the old Mimir; without
    /// a word it says nothing that is an answer.
    old_known_hosts: RefCell<Option<Response>>,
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
    /// Why the core does not let a pane go, if it does not.
    detach_fails: RefCell<Option<String>>,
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
        if matches!(request, Request::UploadToPane { .. }) && self.upload_hangs.get() {
            self.requests.borrow_mut().push(request);
            return Box::pin(std::future::pending());
        }
        if matches!(request, Request::OpenSshPane { .. }) && self.host_pane_hangs.get() {
            self.requests.borrow_mut().push(request);
            return Box::pin(std::future::pending());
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
            // A key on a hardware key is made in a pane of its own; a test
            // of a connection has one too.
            Request::OpenPane { .. }
            | Request::OpenSshPane { .. }
            | Request::TestSshProfile { .. }
            | Request::AnswerOtherKeys { .. }
            | Request::MakeHardwareSshKey { .. } => {
                self.panes_opened.set(self.panes_opened.get() + 1);
                Response::PaneOpened {
                    pane: PaneId(self.panes_opened.get()),
                }
            }
            Request::Paste {
                confirmed: false, ..
            } if self.paste_needs_confirmation.get() => Response::PasteNeedsConfirmation,
            Request::ListProfiles {} => Response::Profiles {
                profiles: self.profiles.borrow().clone(),
                damaged: self.profiles_damaged.get(),
            },
            Request::SaveProfile { .. } if !self.profile_problems.borrow().is_empty() => {
                Response::ProfileRefused {
                    problems: self.profile_problems.borrow().clone(),
                }
            }
            Request::SaveProfile { profile } => {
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
                    }
                })
            }
            Request::AddVaultKey { proof, .. } if !self.proves(proof) => Self::wrong_proof(),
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
                    }
                }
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
            Request::ReadPane { .. } => Response::PaneContent {
                text: self.content.borrow().clone(),
                columns: 80,
                rows: 24,
                complete: true,
                marker: None,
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
            Request::PaneRemote { .. } => Response::PaneRemote {
                remote: self.remote.borrow().clone(),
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

fn open_without_pane(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::new(client, FirstPanes::Plain, window, cx));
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

#[gpui::test]
fn a_new_workspace_asks_for_one_pane_with_the_users_shell(cx: &mut TestAppContext) {
    let setup = open_without_pane(cx);

    assert_eq!(
        setup.core.take(),
        [Request::OpenPane {
            command: None,
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        }]
    );
}

#[gpui::test]
fn an_announced_pane_is_shown_and_gets_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_without_pane(cx);
    setup.core.take();

    setup.announce(1);

    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("l s enter");
    assert_eq!(
        setup.core.take(),
        [
            Request::Input {
                pane: PaneId(1),
                bytes: b"l".to_vec()
            },
            Request::Input {
                pane: PaneId(1),
                bytes: b"s".to_vec()
            },
            Request::Input {
                pane: PaneId(1),
                bytes: b"\r".to_vec()
            },
        ]
    );
}

#[gpui::test]
fn the_pane_tells_the_core_how_many_cells_fit(cx: &mut TestAppContext) {
    let mut setup = open_without_pane(cx);
    setup.announce(1);

    let resize = setup
        .core
        .requests
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            Request::Resize {
                pane,
                columns,
                rows,
                cell_width,
                cell_height,
            } => Some((*pane, *columns, *rows, *cell_width, *cell_height)),
            _ => None,
        })
        .expect("a resize request");

    let (pane, columns, rows, cell_width, cell_height) = resize;
    assert_eq!(pane, PaneId(1));
    assert!(columns > 100 && rows > 30, "{columns} by {rows}");
    assert!(cell_width > 0 && cell_height > 0);
}

#[gpui::test]
fn output_and_resizes_from_the_core_reach_the_pane(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"hello".to_vec(),
    });
    assert_eq!(setup.row(1, 0), "hello");

    setup.event(Event::Resized {
        pane: PaneId(1),
        columns: 100,
        rows: 30,
    });
    let size = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let terminal = workspace.pane_view(PaneId(1)).unwrap().read(cx).terminal();
        (terminal.columns(), terminal.screen_lines())
    });
    assert_eq!(size, (100, 30));
}

#[gpui::test]
fn the_header_says_while_the_program_has_the_mouse_and_clicks_reach_the_core(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    assert!(setup.cx.debug_bounds("pane-mouse-1").is_none());

    // The program asks for clicks in the SGR encoding, as tmux does.
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?1000h\x1b[?1006h".to_vec(),
    });
    let mark = setup
        .cx
        .debug_bounds("pane-mouse-1")
        .expect("the header says that the program has the mouse");
    // It is in the header, above the grid.
    let geometry = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(1)).expect("the pane exists");
        view.read(cx).geometry().expect("the pane was painted")
    });
    assert!(mark.bottom() <= geometry.bounds.top());

    // A click in the pane is the program's.
    setup
        .cx
        .simulate_click(geometry.cell_center(0, 0), Modifiers::none());
    setup.cx.run_until_parked();
    let input: Vec<u8> = setup
        .core
        .take()
        .into_iter()
        .flat_map(|request| match request {
            Request::Input {
                pane: PaneId(1),
                bytes,
            } => bytes,
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(input, b"\x1b[<0;1;1M\x1b[<0;1;1m");

    // Once it gives the mouse back the mark goes.
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?1000l".to_vec(),
    });
    assert!(setup.cx.debug_bounds("pane-mouse-1").is_none());
}

#[gpui::test]
fn events_for_a_pane_that_is_not_there_are_ignored(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    for event in [
        Event::Output {
            pane: PaneId(9),
            bytes: b"x".to_vec(),
        },
        Event::Resized {
            pane: PaneId(9),
            columns: 10,
            rows: 10,
        },
        Event::Title {
            pane: PaneId(9),
            title: Some("x".into()),
        },
        Event::Bell { pane: PaneId(9) },
        Event::PaneClosed { pane: PaneId(9) },
    ] {
        setup.event(event);
    }

    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn splitting_puts_a_new_pane_beside_or_below_the_active_one(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.cx.dispatch_action(SplitRight);
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(2);
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.active(), Some(PaneId(2)), "the new pane is active");

    setup.cx.dispatch_action(SplitDown);
    setup.announce(3);
    assert_eq!(setup.shape(), "[1 {2 3}]");

    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take().last(),
        Some(&Request::Input {
            pane: PaneId(3),
            bytes: b"x".to_vec()
        })
    );
}

#[gpui::test]
fn the_split_keys_work_from_inside_a_pane(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-d");
    setup.announce(2);
    setup.cx.simulate_keystrokes("ctrl-shift-e");
    setup.announce(3);

    assert_eq!(setup.shape(), "[1 {2 3}]");
    let typed = setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::Input { .. }));
    assert!(
        !typed,
        "the keys of the workspace are not input for the program"
    );
}

#[gpui::test]
fn a_pane_announced_before_its_request_is_answered_still_lands_in_its_place(
    cx: &mut TestAppContext,
) {
    // The announcement and the response travel on different paths; either
    // may come first. Here pane 2 is announced with no request made: it
    // goes to the default place, right of the active pane.
    let mut setup = open(cx);

    setup.announce(2);

    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn a_pane_whose_program_ended_is_closed(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.core.take();

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(0),
    });
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(2) }]);
    assert_eq!(setup.shape(), "[1 2]", "it stays until the core confirms");

    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(setup.shape(), "1");
    assert_eq!(
        setup.active(),
        Some(PaneId(1)),
        "the keyboard goes to a neighbour"
    );
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn the_close_key_asks_the_core_to_close_the_active_pane(cx: &mut TestAppContext) {
    let setup = open(cx);
    // The shell waits at its prompt: nothing to ask the user about.
    setup.core.shell_waits.set(Some(Some(true)));

    setup.cx.simulate_keystrokes("ctrl-shift-w");
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
    setup.cx.dispatch_action(ClosePane);
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ],
        "asking twice is harmless"
    );
}

#[gpui::test]
fn the_workspace_says_when_its_last_pane_is_gone(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let empty = Rc::new(Cell::new(0));
    setup.cx.update(|_, cx| {
        let empty = empty.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            assert_eq!(*event, WorkspaceEvent::Empty);
            empty.set(empty.get() + 1);
        })
        .detach();
    });

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.shape(), "");
    assert_eq!(empty.get(), 1);
}

#[gpui::test]
fn pasting_goes_to_the_core_which_applies_the_rules(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));

    setup.cx.simulate_keystrokes("ctrl-shift-v");

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "one\ntwo".into(),
            confirmed: false,
        }]
    );
}

#[gpui::test]
fn a_paste_the_core_holds_back_is_sent_again_after_the_users_yes(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.paste_needs_confirmation.set(true);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));
    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.core.take();
    let question = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            let view = workspace.pane_view(PaneId(1)).unwrap().read(cx);
            view.held_back_paste().map(str::to_owned)
        })
    };
    assert_eq!(question(&mut setup).as_deref(), Some("one\ntwo"));

    setup.cx.simulate_keystrokes("enter");

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "one\ntwo".into(),
            confirmed: true,
        }]
    );
    assert_eq!(question(&mut setup), None);
}

#[gpui::test]
fn a_pane_that_cannot_open_is_reported(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup.core.opening_fails.set(true);
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .notice()
            .map(str::to_owned)),
        None
    );

    setup.cx.dispatch_action(SplitRight);
    setup.cx.run_until_parked();

    let notice = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("no such program"), "{notice}");
    assert!(setup.cx.debug_bounds("notice").is_some(), "and it is shown");
}

#[gpui::test]
fn the_title_of_a_program_is_kept(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });

    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .pane_title(PaneId(1))
            .map(str::to_owned)),
        Some("vim notes.txt".to_owned())
    );
}

#[gpui::test]
fn a_notice_stays_until_it_is_clicked_away(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.show_notice("something went wrong".into(), cx)
    });
    let notice = setup
        .cx
        .debug_bounds("notice")
        .expect("the notice is shown");

    setup.cx.simulate_keystrokes("x");
    assert!(
        setup.cx.debug_bounds("notice").is_some(),
        "typing leaves it"
    );

    setup
        .cx
        .simulate_click(notice.center(), gpui::Modifiers::none());

    assert!(setup.cx.debug_bounds("notice").is_none());
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .notice()
            .map(str::to_owned)),
        None
    );
}

#[gpui::test]
fn the_focus_keys_move_the_keyboard_to_the_pane_on_that_side(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [input(1, b"x")],
        "typing goes to that pane, and the focus key was not typed"
    );

    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert_eq!(setup.active(), Some(PaneId(2)), "the upper of the two");
    setup.cx.simulate_keystrokes("ctrl-shift-down");
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.cx.simulate_keystrokes("ctrl-shift-up");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("y");
    assert_eq!(setup.core.take(), [input(2, b"y")]);
}

#[gpui::test]
fn a_focus_key_without_a_pane_on_that_side_does_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-right");
    setup.cx.simulate_keystrokes("ctrl-shift-up");
    setup.cx.simulate_keystrokes("ctrl-shift-down");

    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(setup.core.take(), [], "nor is the key typed");
}

#[gpui::test]
fn the_workspace_knows_where_its_panes_and_headers_are(cx: &mut TestAppContext) {
    // What the pointer does goes by these places, so they have to be the
    // places the panes are painted at.
    let mut setup = open_one_beside_two(cx);

    for pane in [1, 2, 3] {
        let bounds = setup.pane_bounds(pane);
        let header = setup.header_bounds(pane);
        let grid = setup.grid(pane);

        // The header lies across the top of the pane.
        let top = Bounds::from_corners(bounds.origin, point(bounds.right(), header.bottom()));
        assert!(same(header, top), "pane {pane}: {header:?} in {bounds:?}");
        assert!(header.size.height > px(10.), "pane {pane}: {header:?}");
        // The grid is all of the pane below the header.
        let rest = Bounds::from_corners(header.bottom_left(), bounds.bottom_right());
        assert!(same(grid, rest), "pane {pane}: {grid:?} is not {rest:?}");
    }
}

#[gpui::test]
fn dragging_a_divider_gives_one_pane_room_from_the_other(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let right = setup.pane_bounds(2);
    let shared = f32::from(left.size.width + right.size.width);
    // Two pixels inside pane 1: the divider is easier to take hold of than
    // its one pixel would be.
    let grip = point(left.right() - px(2.), left.center().y);

    setup.press(grip);
    setup.drag_to(point(grip.x + px(100.), grip.y));

    let shares = setup.shares();
    assert!(
        (shares[0][0] - (0.5 + 100. / shared)).abs() < 1e-3,
        "{shares:?}"
    );
    assert!((shares[0][0] + shares[0][1] - 1.).abs() < 1e-4);
    assert!(near(setup.pane_bounds(1).right(), left.right() + px(100.)));

    // Far outside the window the drag goes on, and pane 1 keeps a minimum.
    setup.drag_to(point(px(-500.), px(-500.)));
    let shares = setup.shares();
    assert!((shares[0][0] - 0.05).abs() < 1e-4, "{shares:?}");
    assert!(!setup.has_selection(1), "the press was not for the pane");

    // The divider follows the pointer back to where it was.
    setup.drag_to(grip);
    let shares = setup.shares();
    assert!((shares[0][0] - 0.5).abs() < 1e-3, "{shares:?}");

    setup.release(grip);
    setup.drag_to(point(grip.x + px(200.), grip.y));
    assert_eq!(setup.shares(), shares, "released is released");
    assert_eq!(setup.core.take(), [], "the core is not asked");
}

#[gpui::test]
fn a_divider_follows_a_pointer_that_reports_faster_than_the_window_paints(cx: &mut TestAppContext) {
    // The same as for the edge of the sidebar: several reports of the
    // pointer between two frames must not add up to more than the way the
    // pointer went.
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right() - px(2.), left.center().y);
    let at = |x: f32| point(grip.x + px(x), grip.y);

    setup.press(grip);
    setup.drag_through_within_a_frame(&[at(30.), at(60.), at(100.)]);
    assert!(
        near(setup.pane_bounds(1).right(), left.right() + px(100.)),
        "{:?} after three steps to the right from {:?}",
        setup.pane_bounds(1).right(),
        left.right()
    );
    setup.drag_through_within_a_frame(&[at(50.), at(0.), at(-40.), at(-80.)]);
    assert!(
        near(setup.pane_bounds(1).right(), left.right() - px(80.)),
        "{:?} after four steps to the left",
        setup.pane_bounds(1).right()
    );
    setup.release(at(-80.));
}

#[gpui::test]
fn a_divider_between_stacked_panes_moves_up_and_down(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    let upper = setup.pane_bounds(2);
    let lower = setup.pane_bounds(3);
    let shared = f32::from(upper.size.height + lower.size.height);
    // Two pixels below pane 2, which is on the header of pane 3: the divider
    // comes before a header it crosses.
    let grip = point(upper.center().x, upper.bottom() + px(2.));
    let higher = point(grip.x + px(300.), grip.y - px(60.));

    setup.press(grip);
    setup.drag_to(higher);
    setup.release(higher);

    let shares = setup.shares();
    assert_eq!(shares[0], [0.5, 0.5], "the split around it is as it was");
    assert!(
        (shares[1][0] - (0.5 - 60. / shared)).abs() < 1e-3,
        "{shares:?}"
    );
    assert_eq!(setup.shape(), "[1 {2 3}]", "and no pane was moved");
    assert_eq!(setup.active(), Some(PaneId(3)), "the keyboard stayed");
}

#[gpui::test]
fn a_divider_drag_ends_when_the_release_was_missed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x + px(100.), grip.y));
    let dragged = setup.shares();
    assert!(dragged[0][0] > 0.54, "{dragged:?}");

    // A move without a button: it was released outside the window.
    setup.move_to(point(grip.x + px(150.), grip.y));
    setup.drag_to(point(grip.x + px(300.), grip.y));

    assert_eq!(setup.shares(), dragged, "the divider stays where it was");
}

#[gpui::test]
fn escape_puts_a_dragged_divider_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let before = setup.shares();
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x - px(200.), grip.y));
    assert!(setup.shares()[0][0] < 0.45);

    setup.cx.simulate_keystrokes("escape");

    let shares = setup.shares();
    assert!((shares[0][0] - before[0][0]).abs() < 1e-3, "{shares:?}");
    setup.drag_to(point(grip.x + px(200.), grip.y));
    assert_eq!(setup.shares(), shares, "the drag is over");
    assert_eq!(setup.core.take(), [], "Escape was not typed");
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

#[gpui::test]
fn a_pane_dropped_on_the_left_of_another_goes_there(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Left), "[2 1 3]");
}

#[gpui::test]
fn a_pane_dropped_on_the_right_of_another_goes_there(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Right), "[2 3 1]");
}

#[gpui::test]
fn a_pane_dropped_on_the_top_of_another_goes_above_it(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Top), "[2 {1 3}]");
}

#[gpui::test]
fn a_pane_dropped_on_the_bottom_of_another_goes_below_it(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Bottom), "[2 {3 1}]");
}

#[gpui::test]
fn the_side_a_dragged_pane_would_take_is_marked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let target = setup.pane_bounds(2);
    let middle = target.center();
    let header = setup.header(1);
    let right = setup.zone(2, Edge::Right);
    let top = setup.zone(2, Edge::Top);
    let own = setup.zone(1, Edge::Left);

    setup.press(header);
    assert!(setup.drop_zones().is_empty(), "not before the pane moves");

    setup.drag_to(right);
    let zones = setup.drop_zones();
    assert_eq!(zones.len(), 1);
    let half = Bounds::from_corners(point(middle.x, target.top()), target.bottom_right());
    assert!(same(zones[0], half), "{:?} is not {half:?}", zones[0]);

    setup.drag_to(top);
    let zones = setup.drop_zones();
    assert_eq!(zones.len(), 1);
    let half = Bounds::from_corners(target.origin, point(target.right(), middle.y));
    assert!(same(zones[0], half), "{:?} is not {half:?}", zones[0]);

    // Over the dragged pane itself there is nowhere to go.
    setup.drag_to(own);
    assert!(setup.drop_zones().is_empty());

    setup.release(own);
    assert_eq!(setup.shape(), "[1 2]", "dropped on itself, a pane stays");
    assert!(setup.drop_zones().is_empty());
}

#[gpui::test]
fn a_click_on_a_header_only_gives_that_pane_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert_eq!(setup.active(), Some(PaneId(2)));
    let header = setup.header(1);
    // A hand is never quite still.
    let nearby = point(header.x + px(2.), header.y + px(1.));

    setup.press(header);
    setup.drag_to(nearby);
    assert!(setup.drop_zones().is_empty());
    setup.release(nearby);

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), [input(1, b"x")]);
}

#[gpui::test]
fn a_pane_dropped_outside_all_panes_stays_where_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let outside = point(px(-40.), px(-40.));

    setup.press(header);
    setup.drag_to(outside);
    assert!(setup.drop_zones().is_empty());
    setup.release(outside);

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_pane_is_not_dropped_when_the_release_was_missed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let zone = setup.zone(2, Edge::Right);
    setup.press(header);
    setup.drag_to(zone);
    assert_eq!(setup.drop_zones().len(), 1);

    // A move without a button: it was released outside the window.
    setup.move_to(zone);

    assert!(setup.drop_zones().is_empty());
    setup.release(zone);
    assert_eq!(setup.shape(), "[1 2]", "it was not dropped");
}

#[gpui::test]
fn escape_gives_up_dragging_a_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let zone = setup.zone(2, Edge::Right);
    setup.press(header);
    setup.drag_to(zone);
    assert_eq!(setup.drop_zones().len(), 1);

    setup.cx.simulate_keystrokes("escape");

    assert!(setup.drop_zones().is_empty());
    setup.drag_to(zone);
    setup.release(zone);
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.core.take(), [], "Escape was not typed");
}

#[gpui::test]
fn escape_without_a_drag_is_input_for_the_program(cx: &mut TestAppContext) {
    let setup = open(cx);

    setup.cx.simulate_keystrokes("escape");

    assert_eq!(setup.core.take(), [input(1, b"\x1b")]);
}

#[gpui::test]
fn closing_the_dragged_pane_ends_the_drag(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let zone = setup.zone(2, Edge::Right);
    setup.press(header);
    setup.drag_to(zone);
    assert_eq!(setup.drop_zones().len(), 1);

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.shape(), "2");
    assert!(setup.drop_zones().is_empty());
    setup.drag_to(zone);
    setup.release(zone);
    assert_eq!(setup.shape(), "2");
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn closing_a_pane_ends_the_drag_of_a_divider(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x + px(50.), grip.y));

    // Pane 1 now ends at a border to pane 3. It is not the border that was
    // taken hold of, so it must not go on where that one stopped.
    setup.event(Event::PaneClosed { pane: PaneId(2) });

    assert_eq!(setup.shape(), "[1 3]");
    let shares = setup.shares();
    setup.drag_to(point(grip.x + px(300.), grip.y));
    setup.release(point(grip.x + px(300.), grip.y));
    assert_eq!(setup.shares(), shares);
}

#[gpui::test]
fn closing_the_last_pane_but_one_ends_the_drag_of_the_last_divider(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x + px(50.), grip.y));

    setup.event(Event::PaneClosed { pane: PaneId(2) });

    setup.drag_to(point(grip.x + px(300.), grip.y));
    setup.release(point(grip.x + px(300.), grip.y));
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn with_no_session_left_the_first_pane_gets_a_new_one(cx: &mut TestAppContext) {
    let setup = open_with_sessions(cx, &[], false);

    let requests = setup.core.take();

    assert_eq!(sessions_asked_for(&requests), [Some("pane-1".to_owned())]);
    // Which sessions there are was asked before the window opened: the
    // workspace asks for its panes right away, without a question first.
    assert!(matches!(requests.first(), Some(Request::OpenPane { .. })));
}

#[gpui::test]
fn sessions_that_are_still_there_are_shown_again(cx: &mut TestAppContext) {
    // Mimir was closed with three panes open; one session is a stranger's.
    let mut setup = open_with_sessions(cx, &["pane-2", "pane-10", "pane-7", "other"], false);

    let requests = setup.core.take();
    assert_eq!(
        sessions_asked_for(&requests),
        [
            Some("pane-2".to_owned()),
            Some("pane-7".to_owned()),
            Some("pane-10".to_owned())
        ],
        "in the order they were made, and only Mimir's own"
    );

    // A new pane gets a name that no session has had.
    for pane in 1..=3 {
        setup.announce(pane);
    }
    setup.cx.dispatch_action(SplitRight);
    assert_eq!(
        sessions_asked_for(&setup.core.take()),
        [Some("pane-11".to_owned())]
    );
}

#[gpui::test]
fn every_new_pane_gets_a_session_of_its_own(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    setup.core.take();

    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.cx.dispatch_action(SplitDown);

    assert_eq!(
        sessions_asked_for(&setup.core.take()),
        [Some("pane-2".to_owned()), Some("pane-3".to_owned())]
    );
}

#[gpui::test]
fn without_tmux_panes_open_all_the_same_and_the_user_is_told_once(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], true);

    let requests = setup.core.take();
    assert_eq!(
        sessions_asked_for(&requests),
        [Some("pane-1".to_owned()), None],
        "the pane is asked for again without a session"
    );
    let notice = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("tmux"), "{notice}");

    // From then on nobody asks for sessions any more.
    setup.announce(1);
    setup.cx.dispatch_action(SplitRight);
    assert_eq!(sessions_asked_for(&setup.core.take()), [None]);
}

#[gpui::test]
fn a_pane_is_called_by_its_programs_title_and_by_what_it_is_without_one(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let label = |setup: &mut Setup, pane: u64| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.pane_label(PaneId(pane)))
    };

    assert_eq!(label(&mut setup, 1).as_deref(), Some("Shell"));

    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    assert_eq!(label(&mut setup, 1).as_deref(), Some("vim notes.txt"));

    // A title of nothing but blanks would leave the header empty.
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("  ".into()),
    });
    assert_eq!(label(&mut setup, 1).as_deref(), Some("Shell"));

    setup.event(Event::Title {
        pane: PaneId(1),
        title: None,
    });
    assert_eq!(label(&mut setup, 1).as_deref(), Some("Shell"));
    assert_eq!(label(&mut setup, 9), None, "no such pane");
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

#[gpui::test]
fn the_sidebar_lists_the_panes_by_what_their_headers_say(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    assert_eq!(sidebar_of(&mut setup).0, [(1, "Shell".to_owned())]);

    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });

    assert_eq!(
        sidebar_of(&mut setup).0,
        [(1, "vim notes.txt".to_owned()), (2, "Shell".to_owned())]
    );
    // All of them under one machine: this one.
    let hosts = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts.len()
    });
    assert_eq!(hosts, 1);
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

#[gpui::test]
fn the_sidebar_shows_the_branch_or_worktree_of_a_pane_and_its_title_where_none_is_known(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    // Two panes that would look alike are told apart by their numbers:
    // nothing else differs between them.
    let titles = [
        (1, "vim notes.txt".to_owned()),
        (2, "Shell #2".to_owned()),
        (3, "Shell #3".to_owned()),
    ];
    assert_eq!(sidebar_of(&mut setup).0, titles);

    *setup.core.branches.borrow_mut() = vec![
        on_branch(1, "feature/login"),
        PaneBranch {
            pane: PaneId(2),
            head: GitHead {
                at: GitAt::Branch {
                    name: "fix/crash".to_owned(),
                },
                worktree: Some("hotfix".to_owned()),
            },
            top: None,
        },
        PaneBranch {
            pane: PaneId(3),
            head: GitHead {
                at: GitAt::Detached {
                    commit: "1a2b3c4".to_owned(),
                },
                worktree: None,
            },
            top: None,
        },
        // A pane the window does not have is not shown.
        on_branch(9, "elsewhere"),
    ];
    a_branch_round(&mut setup);

    assert_eq!(
        sidebar_of(&mut setup).0,
        [
            (1, "feature/login".to_owned()),
            (2, "worktree hotfix".to_owned()),
            (3, "detached at 1a2b3c4".to_owned()),
        ]
    );
    // The header of the pane says its title, as before, and so is the
    // gate told: the branch is the user's view and no tool's.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("vim notes.txt"));
    assert_eq!(panes_for_the_gate(&mut setup)[0].title, "vim notes.txt");
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_branch(PaneId(1))
        }),
        Some("feature/login".to_owned())
    );

    // What is said about the pane follows the branch as it follows a
    // title: an isolated pane shows its branch, and that it is isolated,
    // with the tag that never gives way (docs/SPEC.md, "Isolierte Panes").
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(
        sidebar_of(&mut setup).0[2],
        (3, "detached at 1a2b3c4".to_owned())
    );
    assert!(
        row_tags(&mut setup, 3).contains(&ISOLATED_TAG.to_owned()),
        "{:?}",
        row_tags(&mut setup, 3)
    );
    setup.cx.dispatch_action(ToggleIsolation);

    // The core cannot say any more: the rows show their titles again.
    *setup.core.branches.borrow_mut() = Vec::new();
    a_branch_round(&mut setup);
    assert_eq!(sidebar_of(&mut setup).0, titles);
}

/// What the core says runs in the foreground of a pane.
fn in_front(pane: u64, program: Option<&str>, directory: Option<&str>) -> PaneForeground {
    PaneForeground {
        pane: PaneId(pane),
        program: program.map(str::to_owned),
        directory: directory.map(str::to_owned),
    }
}

#[gpui::test]
fn the_header_and_the_row_say_name_agent_title_foreground_or_shell_in_this_order(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let both = |setup: &mut Setup| {
        (
            heading_of(setup, 2).unwrap_or_default(),
            sidebar_of(setup).0[1].1.clone(),
        )
    };
    // Nothing known: the word for a shell, and as pane 1 says the same,
    // the number that tells them apart.
    assert_eq!(
        both(&mut setup),
        ("Shell #2".to_owned(), "Shell #2".to_owned())
    );

    // The program in the foreground and the last part of where it works.
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(2, Some("vim"), Some("mimir-rs")),
        // A pane the window does not have is not shown.
        in_front(9, Some("top"), None),
    ];
    a_branch_round(&mut setup);
    let front = "vim · mimir-rs".to_owned();
    assert_eq!(both(&mut setup), (front.clone(), front));
    // Only one of the two is said alone.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(2, None, Some("srv"))];
    a_branch_round(&mut setup);
    assert_eq!(both(&mut setup).0, "srv");

    // A title the program set comes before that.
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("make test".into()),
    });
    assert_eq!(
        both(&mut setup),
        ("make test".to_owned(), "make test".to_owned())
    );

    // An agent Mimir found comes before the title, by its product name.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(2, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    let (header, _) = both(&mut setup);
    assert_eq!(header, "Claude Code");
    *setup.core.states.borrow_mut() = vec![pane_agent(2, AgentKind::OpenCode, AgentState::Working)];
    a_round(&mut setup);
    assert_eq!(both(&mut setup).0, "OpenCode");

    // The name the user gave it comes first.
    name_active_pane(&mut setup, "build");
    assert_eq!(both(&mut setup), ("build".to_owned(), "build".to_owned()));

    // And each falls back when it goes: the agent ends, the name goes.
    *setup.core.states.borrow_mut() = Vec::new();
    a_round(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-r backspace enter");
    assert_eq!(both(&mut setup).0, "make test");
    // The gate is told the title as before, nothing of the rest.
    assert_eq!(panes_for_the_gate(&mut setup)[1].title, "make test");
}

#[gpui::test]
fn a_title_that_changes_while_the_pane_is_open_changes_the_header_and_the_row(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    for title in ["vim a.txt", "vim b.txt", "htop"] {
        setup.event(Event::Title {
            pane: PaneId(1),
            title: Some(title.into()),
        });
        assert_eq!(heading_of(&mut setup, 1).as_deref(), Some(title));
        assert_eq!(sidebar_of(&mut setup).0[0].1, title);
    }
    // A program that takes its title back leaves the next in line.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(1, Some("bash"), Some("u"))];
    a_branch_round(&mut setup);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: None,
    });
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · u"));
}

#[gpui::test]
fn a_hostile_title_is_shown_as_cleaned_data_and_cut(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("  ok\u{202e}gnp.exe\u{200b}\u{1b}[2J\u{7}  ".into()),
    });
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("okgnp.exe[2J"));
    let long = "w".repeat(200);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some(long),
    });
    let shown = heading_of(&mut setup, 1).unwrap();
    assert_eq!(shown.chars().count(), workspace::MAX_SHOWN_TITLE);
    assert!(shown.ends_with('…'), "{shown}");
    // A title of nothing but such characters is none.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(1, Some("bash"), None)];
    a_branch_round(&mut setup);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("\u{200b}\u{202e} \u{1b}".into()),
    });
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash"));
    assert_eq!(
        workspace::shown_title("a\u{2066}b\u{e0041}c").as_deref(),
        Some("abc")
    );
}

#[gpui::test]
fn a_pane_on_a_host_names_its_host_in_the_header_and_not_in_the_row(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let host = build_box().label();
    // Over SSH with tmux the program in the pane sets no title (its TERM
    // is tmux's): the core says what runs there instead.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(3, Some("cargo"), Some("api"))];
    a_branch_round(&mut setup);

    let header = heading_of(&mut setup, 3).unwrap();
    assert_eq!(header, format!("cargo · api · {host}"));
    let row = sidebar_of(&mut setup)
        .0
        .into_iter()
        .find(|(pane, _)| *pane == 3)
        .expect("a row")
        .1;
    assert_eq!(row, "cargo · api");
    // A pane of this machine names no host; beside pane 2, which says the
    // same, it carries its number.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("Shell #1"));
}

#[gpui::test]
fn a_named_pane_shows_its_name_in_the_sidebar_and_not_its_branch(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.branches.borrow_mut() = vec![on_branch(1, "main"), on_branch(2, "main")];
    a_branch_round(&mut setup);

    name_active_pane(&mut setup, "build");

    assert_eq!(
        sidebar_of(&mut setup).0,
        [(1, "main".to_owned()), (2, "build".to_owned())]
    );
    // The branch is not forgotten: it is only not what the row says.
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_branch(PaneId(2))
        }),
        Some("main".to_owned())
    );
}

#[gpui::test]
fn where_in_git_the_panes_work_is_asked_less_often_than_what_the_agents_do(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    // From the start, for all panes at once.
    let asked = setup.core.branches_asked.get();
    assert!(asked >= 1);
    // Not with every question about the agents,
    a_round(&mut setup);
    assert_eq!(setup.core.branches_asked.get(), asked);
    // but once in its own while.
    a_branch_round(&mut setup);
    assert_eq!(setup.core.branches_asked.get(), asked + 1);
}

#[gpui::test]
fn the_sidebar_picks_out_the_pane_with_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    assert_eq!(sidebar_of(&mut setup).1, Some(PaneId(2)));

    setup.cx.simulate_keystrokes("ctrl-shift-left");

    assert_eq!(sidebar_of(&mut setup).1, Some(PaneId(1)));
}

#[gpui::test]
fn a_pane_chosen_in_the_sidebar_gets_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.core.take();

    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    sidebar.update(setup.cx, |_, cx| {
        cx.emit(SidebarEvent::PaneChosen(PaneId(1)))
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.active(), Some(PaneId(1)));
    // What is typed now goes to that pane.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_pane_that_is_gone_leaves_the_sidebar(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(
        sidebar_of(&mut setup),
        (vec![(2, "Shell".to_owned())], Some(PaneId(2)))
    );
}

#[gpui::test]
fn the_sidebar_can_be_put_away_and_the_panes_take_its_room(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let shown = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.sidebar_shown())
    };
    assert!(shown(&mut setup), "the sidebar is there from the start");
    let beside = setup.pane_bounds(1);
    assert_eq!(beside.left(), px(mimir_ui::theme::SIDEBAR_WIDTH));

    setup.cx.simulate_keystrokes("ctrl-shift-b");
    assert!(!shown(&mut setup));
    assert_eq!(setup.pane_bounds(1).left(), px(0.));
    assert!(setup.pane_bounds(1).size.width > beside.size.width);
    // The keyboard stays with the pane.
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take().len(), 1);

    setup.cx.dispatch_action(ToggleSidebar);
    assert!(shown(&mut setup));
    assert_eq!(setup.pane_bounds(1), beside);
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

#[gpui::test]
fn the_edge_of_the_sidebar_follows_the_pointer(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let start = sidebar_width(&mut setup);
    assert_eq!(start, px(mimir_ui::theme::SIDEBAR_WIDTH));
    let edge = sidebar_edge(&mut setup);

    setup.press(edge);
    setup.drag_to(point(edge.x + px(60.), edge.y));
    assert!(near(sidebar_width(&mut setup), start + px(60.)));

    setup.drag_to(point(edge.x - px(40.), edge.y + px(90.)));
    setup.release(point(edge.x - px(40.), edge.y + px(90.)));
    assert!(near(sidebar_width(&mut setup), start - px(40.)));

    // Released, it stays where it is.
    setup.move_to(point(edge.x + px(200.), edge.y));
    assert!(near(sidebar_width(&mut setup), start - px(40.)));
    // The press on the edge was no click into the pane or the sidebar: the
    // keyboard is where it was.
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn the_edge_of_the_sidebar_follows_a_pointer_that_reports_faster_than_the_window_paints(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let start = sidebar_width(&mut setup);
    let edge = sidebar_edge(&mut setup);
    let window = setup.pane_bounds(1).right();
    let at = |x: f32| point(edge.x + px(x), edge.y);

    // Three reports between two frames, each a step further right: the
    // edge is where the last one put it, not a step further for each.
    setup.press(edge);
    setup.drag_through_within_a_frame(&[at(20.), at(40.), at(60.)]);
    assert!(
        near(sidebar_width(&mut setup), start + px(60.)),
        "{:?} after three steps to the right from {start:?}",
        sidebar_width(&mut setup)
    );

    // Back past where it began, the same way.
    setup.drag_through_within_a_frame(&[at(30.), at(0.), at(-20.), at(-40.)]);
    assert!(
        near(sidebar_width(&mut setup), start - px(40.)),
        "{:?} after four steps to the left",
        sidebar_width(&mut setup)
    );

    // The limits hold within a frame as well: half the window at most,
    // and the least width, each reached in several reports.
    let far = |x: Pixels| point(x, edge.y);
    setup.drag_through_within_a_frame(&[
        far(window * 0.4),
        far(window * 0.7),
        far(window - px(5.)),
    ]);
    assert!(
        near(sidebar_width(&mut setup), window / 2.),
        "{:?} at the widest, of a window of {window:?}",
        sidebar_width(&mut setup)
    );
    setup.drag_through_within_a_frame(&[far(window * 0.3), far(px(40.)), far(px(3.))]);
    assert_eq!(
        sidebar_width(&mut setup),
        px(mimir_ui::theme::SIDEBAR_MIN_WIDTH)
    );
    setup.release(far(px(3.)));
}

#[gpui::test]
fn the_sidebar_keeps_a_least_width_and_leaves_the_panes_half_the_window(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let edge = sidebar_edge(&mut setup);
    let window = setup.pane_bounds(1).right();

    setup.press(edge);
    setup.drag_to(point(px(3.), edge.y));
    assert_eq!(
        sidebar_width(&mut setup),
        px(mimir_ui::theme::SIDEBAR_MIN_WIDTH)
    );

    setup.drag_to(point(window - px(5.), edge.y));
    assert!(near(sidebar_width(&mut setup), window / 2.));
    setup.release(point(window - px(5.), edge.y));
}

#[gpui::test]
fn escape_puts_the_edge_of_the_sidebar_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let start = sidebar_width(&mut setup);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x + px(80.), edge.y));
    setup.core.take();

    setup.cx.simulate_keystrokes("escape");

    assert_eq!(sidebar_width(&mut setup), start);
    assert_eq!(
        setup.core.take(),
        [],
        "the key was not input for the program"
    );
    setup.drag_to(point(edge.x + px(120.), edge.y));
    assert_eq!(sidebar_width(&mut setup), start);
}

#[gpui::test]
fn a_sidebar_that_was_put_away_comes_back_as_wide_as_it_was(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(30.), edge.y));
    setup.release(point(edge.x - px(30.), edge.y));
    let narrow = sidebar_width(&mut setup);

    setup.cx.dispatch_action(ToggleSidebar);
    assert_eq!(sidebar_width(&mut setup), px(0.));
    // Nothing to take hold of where the edge was.
    setup.press(point(px(0.), edge.y));
    setup.drag_to(point(px(100.), edge.y));
    setup.release(point(px(100.), edge.y));
    assert_eq!(sidebar_width(&mut setup), px(0.));

    setup.cx.dispatch_action(ToggleSidebar);
    assert_eq!(sidebar_width(&mut setup), narrow);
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

#[gpui::test]
fn a_minimised_pane_leaves_the_arrangement_and_its_program_runs_on(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-m");

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(minimised(&mut setup), [3]);
    // Nothing is said to the core: the program is not ended.
    assert_eq!(setup.core.take(), []);
    // The keyboard goes to a pane that is still shown.
    assert_eq!(setup.active(), Some(PaneId(2)));
    // The pane still takes what its program writes, and the sidebar still
    // lists it, as minimised.
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"while away".to_vec(),
    });
    assert_eq!(sidebar_of(&mut setup).0.len(), 3);
    assert_eq!(minimised_in_the_sidebar(&mut setup), [3]);
}

#[gpui::test]
fn a_minimised_pane_comes_back_to_where_it_was(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.simulate_keystrokes("ctrl-shift-up");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(setup.shape(), "[1 3]");

    setup.cx.simulate_keystrokes("ctrl-shift-o");

    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(minimised_in_the_sidebar(&mut setup), [] as [u64; 0]);
    assert_eq!(setup.active(), Some(PaneId(2)));
    // It shows what its program wrote in the meantime: the view is the one
    // from before.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_pane_whose_neighbours_are_gone_comes_back_beside_the_active_one(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(setup.shape(), "[1 2]");
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(setup.shape(), "1");

    setup.cx.dispatch_action(RestorePane);

    assert_eq!(setup.shape(), "[1 3]");
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[gpui::test]
fn the_pane_minimised_last_comes_back_first(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane); // 3
    setup.cx.dispatch_action(MinimizePane); // 2, the active one after that
    assert_eq!(minimised(&mut setup), [3, 2]);

    setup.cx.dispatch_action(RestorePane);
    assert_eq!(minimised(&mut setup), [3]);
    assert_eq!(setup.active(), Some(PaneId(2)));

    setup.cx.dispatch_action(RestorePane);
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(setup.active(), Some(PaneId(3)));
    // With nothing minimised the key does nothing.
    setup.cx.dispatch_action(RestorePane);
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[gpui::test]
fn choosing_a_minimised_pane_in_the_sidebar_brings_it_back(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());

    sidebar.update(setup.cx, |_, cx| {
        cx.emit(SidebarEvent::PaneChosen(PaneId(3)))
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
}

#[gpui::test]
fn with_every_pane_minimised_the_window_stays_and_says_how_to_get_them_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let empty = Rc::new(Cell::new(0));
    setup.cx.update(|_, cx| {
        let empty = empty.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            assert_eq!(*event, WorkspaceEvent::Empty);
            empty.set(empty.get() + 1);
        })
        .detach();
    });

    setup.cx.simulate_keystrokes("ctrl-shift-m");

    assert_eq!(setup.shape(), "");
    assert_eq!(empty.get(), 0, "a minimised pane is not a closed one");
    assert_eq!(setup.active(), None);
    assert!(
        setup.cx.debug_bounds("all-minimised").is_some(),
        "the empty room says where the panes are"
    );
    // Nothing typed now reaches a program.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), []);

    // The key still works without a pane that has the keyboard.
    setup.cx.simulate_keystrokes("ctrl-shift-o");
    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(setup.cx.debug_bounds("all-minimised").is_none());
}

#[gpui::test]
fn a_minimised_pane_that_ends_is_gone_for_good(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(sidebar_of(&mut setup).0.len(), 2);
    setup.cx.dispatch_action(RestorePane);
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_last_pane_closing_while_others_are_minimised_does_not_end_the_window(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.cx.dispatch_action(MinimizePane);
    let empty = Rc::new(Cell::new(0));
    setup.cx.update(|_, cx| {
        let empty = empty.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            assert_eq!(*event, WorkspaceEvent::Empty);
            empty.set(empty.get() + 1);
        })
        .detach();
    });

    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert_eq!(empty.get(), 0);
    assert_eq!(minimised(&mut setup), [2]);

    // The minimised pane closing as well leaves nothing.
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(empty.get(), 1);
}

#[gpui::test]
fn a_zoomed_pane_takes_the_room_of_all_panes(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    let left = setup.pane_bounds(1);
    let before = setup.pane_bounds(3);
    let top_right = setup.pane_bounds(2);

    setup.cx.simulate_keystrokes("ctrl-shift-z");

    assert_eq!(zoomed(&mut setup), Some(PaneId(3)));
    let now = setup.pane_bounds(3);
    assert_eq!(now.origin, left.origin);
    assert_eq!(now.right(), before.right());
    assert_eq!(now.bottom(), before.bottom());
    assert_eq!(now.top(), top_right.top());
    // The others are not shown, and still there.
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.core.take(), [], "nothing is closed or opened");

    // The same key puts everything back.
    setup.cx.dispatch_action(ZoomPane);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.pane_bounds(3), before);
    assert_eq!(setup.pane_bounds(1), left);
}

#[gpui::test]
fn giving_the_keyboard_to_another_pane_ends_the_zoom(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(ZoomPane);

    setup.cx.simulate_keystrokes("ctrl-shift-left");

    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(3)))
        .is_some());
}

#[gpui::test]
fn a_new_pane_a_closed_pane_and_a_minimised_pane_end_the_zoom(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);

    setup.cx.dispatch_action(ZoomPane);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(4);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(4)));

    setup.cx.dispatch_action(ZoomPane);
    assert_eq!(zoomed(&mut setup), Some(PaneId(4)));
    setup.event(Event::PaneClosed { pane: PaneId(4) });
    assert_eq!(zoomed(&mut setup), None);

    let active = setup.active().expect("a pane has the keyboard");
    setup.cx.dispatch_action(ZoomPane);
    assert_eq!(zoomed(&mut setup), Some(active));
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(minimised(&mut setup), [active.0]);
}

#[gpui::test]
fn a_pane_chosen_in_the_sidebar_while_another_is_zoomed_is_shown(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(ZoomPane);
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());

    sidebar.update(setup.cx, |_, cx| {
        cx.emit(SidebarEvent::PaneChosen(PaneId(1)))
    });
    setup.cx.run_until_parked();

    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(1)));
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

#[gpui::test]
fn the_header_of_a_pane_has_its_buttons_at_the_right_end(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header_bounds(1);
    let order = [
        HeaderButton::SplitRight,
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ];

    let places: Vec<Bounds<Pixels>> = order
        .iter()
        .map(|which| button(&mut setup, 1, *which).expect("a wide header shows every button"))
        .collect();

    // Side by side in this order, as high as the header, the last one at
    // its right end.
    for pair in places.windows(2) {
        assert!(near(pair[0].right(), pair[1].left()), "{pair:?}");
    }
    for place in &places {
        assert!(near(place.top(), header.top()) && near(place.bottom(), header.bottom()));
        assert!(place.left() >= header.left());
    }
    assert!(near(places[4].right(), header.right()));
    // A pane that is not there has none.
    assert_eq!(button(&mut setup, 9, HeaderButton::Close), None);
}

#[gpui::test]
fn the_minimise_button_puts_its_pane_away(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    // Not the pane with the keyboard: the button acts on its own pane.
    click_button(&mut setup, 1, HeaderButton::Minimize);

    assert_eq!(minimised(&mut setup), [1]);
    assert_eq!(setup.shape(), "2");
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(setup.core.take(), [], "the program is not ended");
}

#[gpui::test]
fn the_zoom_button_gives_its_pane_the_room_and_takes_it_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    click_button(&mut setup, 1, HeaderButton::Zoom);
    assert_eq!(zoomed(&mut setup), Some(PaneId(1)));
    assert_eq!(
        setup.active(),
        Some(PaneId(1)),
        "the pane that is shown has the keyboard"
    );

    // The button is at the right end of the larger header now.
    click_button(&mut setup, 1, HeaderButton::Zoom);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_close_button_asks_the_core_to_close_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // The shell waits at its prompt: nothing to ask the user about.
    setup.core.shell_waits.set(Some(Some(true)));

    click_button(&mut setup, 1, HeaderButton::Close);
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
    // The pane goes when the core says so.
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_split_buttons_open_a_pane_beside_and_below_their_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    click_button(&mut setup, 1, HeaderButton::SplitRight);
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(3);
    assert_eq!(setup.shape(), "[1 3 2]");

    click_button(&mut setup, 2, HeaderButton::SplitDown);
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(4);
    assert_eq!(setup.shape(), "[1 3 {2 4}]");
}

#[gpui::test]
fn a_press_on_a_button_does_not_take_hold_of_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let at = button(&mut setup, 1, HeaderButton::SplitDown)
        .expect("the button")
        .center();
    let far = setup.zone(2, Edge::Right);

    setup.press(at);
    setup.drag_to(far);
    setup.release(far);

    assert_eq!(setup.shape(), "[1 2]", "the pane was not dragged");
}

#[gpui::test]
fn a_narrow_pane_keeps_the_buttons_at_the_right_as_long_as_they_fit(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // An agent in pane 1, so that its header would have the action.
    with_agents(&mut setup, &[1]);
    // Pane 1 is squeezed by the border between the panes.
    let border = point(setup.pane_bounds(2).left(), setup.pane_bounds(2).center().y);
    let target = point(setup.pane_bounds(1).left() + px(130.), border.y);
    setup.press(border);
    setup.drag_to(target);
    setup.release(target);
    let header = setup.header_bounds(1);
    assert!(header.size.width < px(160.), "{header:?}");

    let close = button(&mut setup, 1, HeaderButton::Close).expect("the last button stays");
    assert!(near(close.right(), header.right()));
    assert_eq!(button(&mut setup, 1, HeaderButton::SplitRight), None);
    // The action for the agent panel stands left of them all and is the
    // widest: it is the first to go. Its key still brings the panel out.
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    // Whatever is shown lies inside the header and leaves the title room.
    for which in [
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ] {
        if let Some(place) = button(&mut setup, 1, which) {
            assert!(
                place.left() >= header.left() + px(60.),
                "{which:?} at {place:?}"
            );
        }
    }
}

#[gpui::test]
fn a_double_click_on_a_header_zooms_the_pane_and_another_takes_it_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Beside the name: a click on the name itself opens the field for a
    // name (21 December 2026), so the double click goes to the rest of the
    // header.
    let title = point(setup.header_bounds(1).left() + px(120.), setup.header(1).y);

    double_click(&mut setup, title);
    assert_eq!(zoomed(&mut setup), Some(PaneId(1)));
    assert_eq!(setup.shape(), "[1 2]", "nothing was dragged");

    let title = point(setup.header_bounds(1).left() + px(120.), setup.header(1).y);
    double_click(&mut setup, title);
    assert_eq!(zoomed(&mut setup), None);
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

#[gpui::test]
fn the_settings_row_of_the_sidebar_opens_the_settings_in_the_place_of_the_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();
    assert!(!settings_shown(&mut setup));

    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);

    assert!(settings_shown(&mut setup));
    let page = setup
        .cx
        .debug_bounds("settings-page")
        .expect("the page was painted");
    assert_eq!(
        page.left(),
        panes_began,
        "right of the sidebar, where the panes were"
    );
    // The panes are not shown, and nothing was said to the core: their
    // programs run on behind the page.
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.core.take(), []);
    assert_eq!(setup.shape(), "[1 2]");
    // What is typed now is not input for a program.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), []);
    // A program may write while the page is shown.
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"behind the page".to_vec(),
    });
}

#[gpui::test]
fn the_key_for_the_settings_opens_them_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert_eq!(setup.core.take(), [], "the key was not input for a program");
    // The pane that had the keyboard has it again.
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"x".to_vec()
        }]
    );
    assert!(setup.cx.debug_bounds("settings-page").is_none());
    assert!(setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)))
        .is_some());
}

#[gpui::test]
fn choosing_a_pane_in_the_sidebar_leaves_the_settings(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(OpenSettings);

    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));

    assert!(!settings_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn a_new_pane_leaves_the_settings(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(OpenSettings);

    // The keys of the window work on the page too.
    setup.cx.simulate_keystrokes("ctrl-shift-d");
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(3);

    assert!(!settings_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[gpui::test]
fn the_settings_say_what_this_installation_does(cx: &mut TestAppContext) {
    use mimir_ui::settings_page::SettingsInfo;
    let setup = open(cx);
    let info = SettingsInfo {
        file: Some("/home/someone/.config/mimir-rs/settings.json".into()),
        software: true,
        ..SettingsInfo::default()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_settings_info(info.clone(), cx)
    });

    setup.cx.dispatch_action(OpenSettings);

    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .settings_page()
            .map(|page| page.read(cx).info().clone())
    });
    assert_eq!(shown, Some(info));
}

#[gpui::test]
fn every_shortcut_the_settings_list_is_bound_to_its_keys(cx: &mut TestAppContext) {
    let setup = open(cx);
    let bound: Vec<String> = setup.cx.update(|_, cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .map(|binding| {
                binding
                    .keystrokes()
                    .iter()
                    .map(|keystroke| {
                        let modifiers = keystroke.modifiers();
                        let mut keys = String::new();
                        for (held, name) in [
                            (modifiers.control, "ctrl-"),
                            (modifiers.alt, "alt-"),
                            (modifiers.shift, "shift-"),
                        ] {
                            if held {
                                keys.push_str(name);
                            }
                        }
                        keys + keystroke.key()
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    });

    for shortcut in mimir_ui::shortcuts::all() {
        // Escape is handled where it is needed, not through the key map of
        // the window.
        if shortcut.keys == "escape" && shortcut.scope == mimir_ui::shortcuts::Scope::Window {
            continue;
        }
        assert!(
            bound.iter().any(|keys| keys == shortcut.keys),
            "{} is listed but bound to nothing; bound are {bound:?}",
            shortcut.keys
        );
    }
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

#[gpui::test]
fn the_layout_names_the_sessions_where_their_panes_stand(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.cx.dispatch_action(SplitDown);
    setup.announce(3);
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(setup.shape(), "[1 2]");

    let layout = layout_of(&mut setup);

    assert_eq!(layout.version, mimir_ui::layout::VERSION);
    // The minimised pane stands where it comes back to.
    assert_eq!(sessions_shape(&layout.tree), "[pane-1 {pane-2 pane-3}]");
    assert_eq!(layout.minimized, ["pane-3"]);
    assert_eq!(layout.sidebar_width, mimir_ui::theme::SIDEBAR_WIDTH);
    assert!(layout.sidebar_shown);
}

#[gpui::test]
fn a_saved_layout_puts_the_sessions_back_where_they_were(cx: &mut TestAppContext) {
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2", "pane-3"], saved_layout());
    for pane in 1..=3 {
        setup.announce(pane);
    }

    // The minimised pane is minimised again, and the sidebar is put away as
    // it was.
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(minimised(&mut setup), [3]);
    assert_eq!(minimised_in_the_sidebar(&mut setup), [3]);
    let shown = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar_shown());
    assert!(!shown);
    // A pane that is shown has the keyboard.
    let active = setup.active().expect("a pane has the keyboard");
    assert!(active == PaneId(1) || active == PaneId(2));
    // The panes have the sizes of the last run: pane 1 a quarter of the
    // width.
    let (left, right) = (setup.pane_bounds(1), setup.pane_bounds(2));
    let whole = right.right() - left.left();
    assert!(near(left.size.width, whole * 0.25), "{left:?} of {whole:?}");

    // What the workspace reports is what it was given.
    assert_eq!(layout_of(&mut setup), saved_layout());
    // Brought back, the pane stands where it stood, and the sidebar comes
    // back as narrow as it was.
    setup.cx.dispatch_action(RestorePane);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    setup.cx.dispatch_action(ToggleSidebar);
    assert_eq!(setup.pane_bounds(1).left(), px(140.));
}

#[gpui::test]
fn sessions_a_layout_does_not_know_are_shown_and_ones_that_are_gone_are_left_out(
    cx: &mut TestAppContext,
) {
    // pane-2 has ended since the last run, and pane-9 is new.
    let mut setup = open_with_layout(cx, &["pane-1", "pane-3", "pane-9"], saved_layout());
    for pane in 1..=3 {
        setup.announce(pane);
    }

    // pane-1 is pane 1, pane-3 is pane 2 and minimised, pane-9 is pane 3
    // and stands at the end.
    assert_eq!(minimised(&mut setup), [2]);
    assert_eq!(setup.shape(), "[1 3]");
    assert_eq!(
        sessions_shape(&layout_of(&mut setup).tree),
        "[pane-1 pane-3 pane-9]"
    );
}

#[gpui::test]
fn a_damaged_layout_leaves_the_panes_side_by_side(cx: &mut TestAppContext) {
    let twice = mimir_ui::layout::Layout {
        tree: Some(Node::Split {
            axis: Axis::Row,
            children: vec![
                Node::Pane("pane-1".to_owned()),
                Node::Pane("pane-1".to_owned()),
            ],
            shares: vec![0.5, 0.5],
        }),
        minimized: Vec::new(),
        ..saved_layout()
    };
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2"], twice);
    for pane in 1..=2 {
        setup.announce(pane);
    }

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
}

#[gpui::test]
fn a_layout_waits_until_every_session_has_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2", "pane-3"], saved_layout());

    // Two of three panes are there: nothing is arranged yet, and what the
    // workspace reports is still the layout it was given, so that nobody
    // writes a half-way arrangement over the saved one.
    setup.announce(1);
    setup.announce(2);
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(layout_of(&mut setup), saved_layout());

    setup.announce(3);
    assert_eq!(minimised(&mut setup), [3]);
    assert_eq!(setup.shape(), "[1 2]");
}

fn ai_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_shown())
}

#[gpui::test]
fn the_ai_row_of_the_sidebar_opens_the_page_about_ai_in_the_place_of_the_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);

    assert!(ai_shown(&mut setup));
    let page = setup
        .cx
        .debug_bounds("ai-page")
        .expect("the page was painted");
    assert_eq!(page.left(), panes_began);
    assert_eq!(setup.core.take(), [], "nothing is said to the core");
    // The keys are not input for a program, and Escape leads back.
    setup.cx.simulate_keystrokes("x escape");
    assert_eq!(setup.core.take(), []);
    assert!(!ai_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn one_page_stands_in_the_place_of_the_panes_at_a_time(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert!(settings_shown(&mut setup));
    assert!(!ai_shown(&mut setup));
    assert!(setup.cx.debug_bounds("ai-page").is_none());

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    assert!(ai_shown(&mut setup));
    assert!(!settings_shown(&mut setup));

    // A pane chosen in the sidebar leaves whichever page is shown.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert!(!ai_shown(&mut setup) && !settings_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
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

#[gpui::test]
fn the_page_about_ai_shows_the_state_it_is_given_before_and_after_it_opens(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(access_on(), 1_766_160_000_000, cx)
    });

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);

    let shown = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace
                .ai_page()
                .map(|page| page.read(cx).state().clone())
        })
    };
    assert_eq!(shown(&mut setup), Some(access_on()));
    // What changes while the page is open is shown at once.
    let off = mimir_ui::ai_page::AiState::default();
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(off.clone(), 1_766_160_005_000, cx)
    });
    assert_eq!(shown(&mut setup), Some(off));
}

#[gpui::test]
fn opening_the_page_about_ai_asks_its_owner_for_what_is_true_now(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open(cx);
    let events = told(&mut setup);

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);

    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::Ai(AiPageEvent::StateRequested)]
    );
}

#[gpui::test]
fn a_switch_on_the_page_about_ai_is_passed_on_and_decides_nothing_here(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let events = told(&mut setup);

    press(&mut setup, "ai-access");

    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::Ai(AiPageEvent::AccessToggled(true))]
    );
    // The page shows what is true, and nobody has said yet that it is on.
    let enabled = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .ai_page()
            .map(|page| page.read(cx).state().enabled)
    });
    assert_eq!(enabled, Some(false));
    assert_eq!(setup.core.take(), [], "nothing of this is for a program");
}

#[gpui::test]
fn copy_on_the_page_about_ai_puts_the_command_into_the_clipboard(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(access_on(), 1_766_160_000_000, cx)
    });
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    // The page is long; the window is made tall enough to show the command.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(6000.)));
    setup.cx.run_until_parked();

    press(&mut setup, "ai-copy");

    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied.as_deref(),
        Some("claude mcp add mimir -- /opt/mimir/mimir mcp")
    );
}

#[gpui::test]
fn the_sidebar_says_that_clients_are_connected_while_the_page_is_closed(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::{AiState, ClientRow};
    let mut setup = open(cx);
    let label = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).ai_label()
        })
    };
    assert_eq!(label(&mut setup), "AI");

    let connected = AiState {
        enabled: true,
        clients: vec![ClientRow {
            role: "mcp".into(),
            name: "claude-code".into(),
            since: 1_766_160_000_000,
        }],
        ..AiState::default()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(connected, 1_766_160_000_000, cx)
    });

    let shown = label(&mut setup);
    assert!(shown.contains('1') && shown != "AI", "{shown}");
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

#[gpui::test]
fn the_first_nine_panes_of_the_sidebar_have_a_digit(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    for pane in 2..=11 {
        setup.cx.dispatch_action(SplitRight);
        setup.announce(pane);
    }

    let digits = digits(&mut setup);

    assert_eq!(digits.len(), 11);
    for (index, (pane, digit)) in digits.iter().enumerate() {
        assert_eq!(*pane, index as u64 + 1);
        let expected = (index < 9).then_some(index as u8 + 1);
        assert_eq!(*digit, expected, "pane {pane}");
    }
}

#[gpui::test]
fn ctrl_shift_and_a_digit_give_the_keyboard_to_the_pane_with_that_digit(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("ctrl-shift-3");
    assert_eq!(setup.active(), Some(PaneId(3)));

    // A digit without a pane does nothing, and none of this is input for a
    // program.
    setup.core.take();
    setup.cx.simulate_keystrokes("ctrl-shift-7");
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn ctrl_shift_and_a_digit_bring_a_minimised_pane_back(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(minimised(&mut setup), [3]);
    // A minimised pane keeps its digit: it is still in the sidebar.
    assert_eq!(digits(&mut setup)[2], (3, Some(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-3");

    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[gpui::test]
fn ctrl_shift_and_a_digit_leave_a_page_and_a_zoom(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.cx.dispatch_action(ZoomPane);
    setup.cx.dispatch_action(OpenSettings);

    setup.cx.simulate_keystrokes("ctrl-shift-2");

    assert!(!settings_shown(&mut setup));
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[test]
fn the_digit_behind_a_shifted_key_depends_on_the_keyboard_layout() {
    use mimir_ui::workspace::digit_of_shifted_key as digit;

    // On Linux a digit key pressed with Shift arrives as the sign printed
    // above the digit, and which sign that is, is the layout's business.
    let german: Vec<Option<usize>> = "!\"§$%&/()"
        .chars()
        .map(|key| digit(&key.to_string(), "German"))
        .collect();
    assert_eq!(german, (1..=9).map(Some).collect::<Vec<_>>());
    let american: Vec<Option<usize>> = "!@#$%^&*("
        .chars()
        .map(|key| digit(&key.to_string(), "English (US)"))
        .collect();
    assert_eq!(american, (1..=9).map(Some).collect::<Vec<_>>());
    // The same sign is another digit on another layout.
    assert_eq!(digit("&", "German"), Some(6));
    assert_eq!(digit("&", "English (US)"), Some(7));
    assert_eq!(digit("&", "German (no dead keys)"), Some(6));
    // A layout that is not known gives no digit, rather than a wrong one,
    // and neither does anything that is no single sign of the row.
    assert_eq!(digit("!", "French"), None);
    assert_eq!(digit("!", ""), None);
    assert_eq!(digit("a", "German"), None);
    assert_eq!(digit("", "German"), None);
    assert_eq!(digit("!!", "German"), None);
    assert_eq!(digit("=", "German"), None);
}

#[gpui::test]
fn ctrl_shift_and_a_digit_work_as_the_keyboard_sends_them(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.set_keyboard_layout("German")
    });

    // Ctrl+Shift+1 on a German keyboard.
    setup.cx.simulate_keystrokes("ctrl-!");
    assert_eq!(setup.active(), Some(PaneId(1)));
    // Ctrl+Shift+3.
    setup.cx.simulate_keystrokes("ctrl-§");
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert_eq!(setup.core.take(), [], "none of it is input for a program");

    // Without Ctrl the sign is typed into the program as always.
    setup.cx.simulate_input("!");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(3),
            bytes: b"!".to_vec()
        }]
    );
}

#[gpui::test]
fn alt_and_a_digit_give_the_keyboard_to_that_pane_on_any_layout(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.set_keyboard_layout("some layout")
    });

    setup.cx.simulate_keystrokes("alt-1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("alt-2");
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_sidebar_names_the_machine_as_the_core_calls_it(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let host = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).overview().hosts[0]
                .host
                .clone()
        })
    };

    // Until the core has said what the machine is called, a word for it:
    // the interface does not look into the system by itself.
    assert_eq!(host(&mut setup), "This machine");

    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.set_host("pi5", cx));

    assert_eq!(host(&mut setup), "pi5");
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

/// Clicks into a field of the profile editor and types into it.
fn type_into_ssh_field(setup: &mut Setup, field: &str, text: &str) {
    press(setup, &format!("ssh-field-{field}"));
    setup.cx.simulate_input(text);
    setup.cx.run_until_parked();
}

#[gpui::test]
fn the_ssh_row_of_the_sidebar_shows_the_profiles_the_core_keeps(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();
    setup.core.profiles.borrow_mut().push(build_box());
    assert!(!ssh_shown(&mut setup));

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    assert!(ssh_shown(&mut setup));
    assert_eq!(setup.core.take(), [Request::ListProfiles {}]);
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["Build box".to_owned()])
    );
    let page = setup
        .cx
        .debug_bounds("ssh-page")
        .expect("the page was painted");
    assert_eq!(page.left(), panes_began, "where the panes were");
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    // What is typed now is not input for a program.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_key_for_ssh_opens_the_page_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-s");
    assert!(ssh_shown(&mut setup));
    setup.core.take();

    setup.cx.simulate_keystrokes("escape");
    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_new_profile_is_saved_by_the_core_and_then_listed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();

    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "name", "Lab");
    type_into_ssh_field(&mut setup, "host", "lab.example.org");
    type_into_ssh_field(&mut setup, "user", "ops");
    // Enter in a field saves.
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    let expected = SshProfile {
        name: "Lab".to_owned(),
        host: "lab.example.org".to_owned(),
        user: "ops".to_owned(),
        ..SshProfile::default()
    };
    assert_eq!(
        setup.core.take(),
        [
            Request::SaveProfile {
                profile: Box::new(expected)
            },
            // The list is the core's: it is asked for again.
            Request::ListProfiles {},
        ]
    );
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["Lab".to_owned()])
    );
}

#[gpui::test]
fn what_the_core_refuses_stays_in_the_editor_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "host", "lab.example.org");
    type_into_ssh_field(&mut setup, "user", "ops");
    let wrong = SshFieldProblem {
        field: SshField::Host,
        problem: SshProblem::Invalid,
    };
    *setup.core.profile_problems.borrow_mut() = vec![wrong];
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    let (view, problems) = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        (page.view(), page.problems())
    });
    assert_eq!(view, SshView::Editor);
    assert_eq!(problems, [wrong]);
    assert_eq!(ssh_field(&mut setup, SshField::Host), "lab.example.org");
    // Nothing was stored, so there is no new list to ask for.
    let asked = setup.core.take();
    assert!(
        matches!(asked.as_slice(), [Request::SaveProfile { .. }]),
        "{asked:?}"
    );
}

#[gpui::test]
fn a_profile_is_deleted_by_the_core_after_the_second_click(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();
    let id = build_box().id;

    // The page names what a row offers by the place of the row.
    press(&mut setup, "ssh-delete-0");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    press(&mut setup, "ssh-delete-yes-0");

    assert_eq!(
        setup.core.take(),
        [Request::DeleteProfile { id }, Request::ListProfiles {}]
    );
    assert_eq!(ssh_rows(&mut setup), (SshView::List, vec![]));
}

#[gpui::test]
fn the_keys_to_choose_from_are_asked_of_the_core(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    press(&mut setup, "ssh-auth-key");
    setup.core.take();

    press(&mut setup, "ssh-choose-key");

    assert_eq!(setup.core.take(), [Request::ListKeys {}]);
    // The core found none; the page says so instead of waiting.
    assert!(setup.cx.debug_bounds("ssh-no-keys").is_some());
}

#[gpui::test]
fn profiles_the_core_could_not_hand_out_are_not_passed_over_in_silence(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    setup.core.profiles_damaged.set(2);

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let notice = notice.expect("the user is told");
    assert!(notice.contains('2'), "{notice}");
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["Build box".to_owned()])
    );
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

#[gpui::test]
fn a_password_typed_for_a_profile_goes_into_the_open_vault(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.vault.set(Some(VaultStatus::Unlocked));
    type_a_profile_with_a_password(&mut setup, "not-a-real-password");

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    // The profile is saved first; the secret follows under the id the core
    // gave the profile.
    let asked = setup.core.take();
    let id = match asked.first() {
        Some(Request::SaveProfile { profile }) => {
            assert_eq!(profile.auth, SshAuth::Password);
            setup.core.profiles.borrow()[0].id.clone()
        }
        other => panic!("{other:?}"),
    };
    assert!(
        asked.contains(&Request::StoreSecret {
            profile: id.clone(),
            slot: SecretSlot::Login,
            secret: SecretText::new("not-a-real-password".to_owned()),
        }),
        "{asked:?}"
    );
    // Nothing that is printed of the requests shows the password.
    assert!(!format!("{asked:?}").contains("not-a-real-password"));
    assert_eq!(
        *setup.core.kept.borrow(),
        [KeptSecret {
            profile: id,
            slot: SecretSlot::Login
        }]
    );
    // Nothing went wrong, and nothing says so.
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn with_the_vault_closed_a_typed_password_is_not_kept_and_the_window_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    type_a_profile_with_a_password(&mut setup, "not-a-real-password");

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    // The profile is saved all the same. (Without a name it is called by
    // its user and host.)
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["ops@lab.example.org".to_owned()])
    );
    assert_eq!(*setup.core.kept.borrow(), []);
    // The user is told that the password was not kept and what opens the
    // way, instead of believing it was. The notice does not repeat it.
    assert!(says_a_failure(&mut setup));
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(!notice.contains("not-a-real-password"));
    assert!(notice.contains("vault"), "{notice}");
}

#[gpui::test]
fn a_profile_saved_without_a_typed_secret_asks_the_vault_for_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.vault.set(Some(VaultStatus::Unlocked));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "host", "lab.example.org");
    type_into_ssh_field(&mut setup, "user", "ops");
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::StoreSecret { .. })),
        "{asked:?}"
    );
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_kept_secret_is_named_at_its_profile_and_forgotten_when_the_user_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let profile = SshProfile {
        auth: SshAuth::Password,
        ..build_box()
    };
    setup.core.profiles.borrow_mut().push(profile.clone());
    setup.core.kept.borrow_mut().push(KeptSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    // The list says where secrets are: in the sealed file, not in a
    // keyring of the system.
    assert!(setup.cx.debug_bounds("ssh-secrets-in-file").is_some());
    press(&mut setup, "ssh-edit-0");
    // The page knows from the vault that a secret is kept for the profile.
    assert!(setup.cx.debug_bounds("ssh-forget").is_some());
    setup.core.take();

    press(&mut setup, "ssh-forget");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    press(&mut setup, "ssh-forget-yes");

    let asked = setup.core.take();
    assert_eq!(
        asked.first(),
        Some(&Request::ForgetSecret {
            profile: profile.id.clone(),
            slot: SecretSlot::Login,
        }),
        "{asked:?}"
    );
    assert_eq!(*setup.core.kept.borrow(), []);
    // The vault was asked again, and nothing is left to forget.
    assert!(setup.cx.debug_bounds("ssh-forget").is_none());
    assert_eq!(notice_of(&mut setup), None);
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

#[gpui::test]
fn the_vault_row_of_the_sidebar_shows_how_the_vault_stands_and_what_it_keeps(
    cx: &mut TestAppContext,
) {
    use mimir_ui::settings_page::{Place, PlaceKind, SettingsInfo};
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();
    let places = vec![Place {
        kind: PlaceKind::Vault,
        path: "/home/someone/.local/share/mimir-rs-vault".into(),
    }];
    setup.workspace.update(setup.cx, |workspace, cx| {
        let info = SettingsInfo {
            places,
            ..SettingsInfo::default()
        };
        workspace.set_settings_info(info, cx)
    });
    setup.core.profiles.borrow_mut().push(build_box());
    // One secret of a profile that is there, one of a profile that is gone.
    *setup.core.kept.borrow_mut() = vec![
        KeptSecret {
            profile: build_box().id,
            slot: SecretSlot::Login,
        },
        KeptSecret {
            profile: "000000000000000000000000000000ff".to_owned(),
            slot: SecretSlot::Jump,
        },
    ];
    assert_eq!(vault_view(&mut setup), None);

    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);

    assert_eq!(
        vault_view(&mut setup),
        Some(VaultView {
            status: Some(VaultStatus::Locked),
            kept: vec![
                KeptRow {
                    profile: build_box().id,
                    name: Some("Build box".to_owned()),
                    slot: SecretSlot::Login,
                },
                KeptRow {
                    profile: "000000000000000000000000000000ff".to_owned(),
                    name: None,
                    slot: SecretSlot::Jump,
                },
            ],
            // Mimir has no SSH key in this test, so no profile logs in
            // with one.
            ssh_keys: Vec::new(),
            key_users: Vec::new(),
            // The profiles of this machine, for naming what an export holds.
            profiles: vec![KnownProfile {
                id: build_box().id,
                name: "Build box".to_owned(),
            }],
            directory: Some("/home/someone/.local/share/mimir-rs-vault".into()),
            // The core has named the vault and no way into it, and no key
            // was asked: there is none that could open this vault.
            name: VAULT.to_owned(),
            ways: Vec::new(),
            key: None,
        })
    );
    // The page stands in the place of the panes; their programs run on
    // behind it.
    let page = setup
        .cx
        .debug_bounds("vault-page")
        .expect("the page was painted");
    assert_eq!(page.left(), panes_began);
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_page_vault_lists_the_ssh_keys_of_mimir_when_it_is_shown_and_when_they_change(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::{SshKeyInfo, SshKeyKind};
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());

    // Shown: the window asks the core for the keys and hands them over.
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    let laptop = KeptKey {
        name: "Laptop".to_owned(),
        kind: SshKeyKind::VaultKey,
    };
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ssh_keys, std::slice::from_ref(&laptop));
    // The vault is locked, and the page still says what it keeps.
    assert!(painted(&mut setup, "vault-key-0"));
    assert!(painted(&mut setup, "vault-keys-kept"));
    assert!(!painted(&mut setup, "vault-empty"));

    // A key is made on the hardware key while the page is shown: when
    // `ssh-keygen` has ended, the page hears of it.
    let stick = SshKeyInfo {
        id: "fedcba9876543210fedcba9876543210".to_owned(), // gitleaks:allow (test dummy, not a key)
        name: "Stick".to_owned(),
        kind: SshKeyKind::HardwareKey {
            verify_required: true,
        },
        ..listed_key()
    };
    setup.core.ssh_keys.borrow_mut().push(stick.clone());
    setup.event(Event::SshKeyMade {
        pane: PaneId(77),
        outcome: mimir_proto::SshKeygenOutcome::Made { key: stick },
    });
    setup.cx.run_until_parked();
    let stick = KeptKey {
        name: "Stick".to_owned(),
        kind: SshKeyKind::HardwareKey {
            verify_required: true,
        },
    };
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ssh_keys, [laptop.clone(), stick.clone()]);
    assert!(painted(&mut setup, "vault-key-1"));

    // A new state of the vault keeps the keys: the view the window hands
    // over is whole.
    type_into_vault_field(&mut setup, "vault-master", MASTER);
    press(&mut setup, "vault-unlock");
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.status, Some(VaultStatus::Unlocked));
    assert_eq!(view.ssh_keys, [laptop, stick]);
}

#[gpui::test]
fn the_page_vault_knows_the_profiles_that_log_in_with_a_key_of_mimir(cx: &mut TestAppContext) {
    use mimir_proto::ssh::SshLogin;
    let mut setup = open_two(cx);
    let key = listed_key();
    setup.core.ssh_keys.borrow_mut().push(key.clone());
    // Two profiles with the key, one without, one with a key that is gone.
    let with_key = |id: &str, name: &str, key: &str| SshProfile {
        id: id.to_owned(),
        name: name.to_owned(),
        login: SshLogin::VaultKey {
            key: key.to_owned(),
            ignore_forward_agent: false,
        },
        ..build_box()
    };
    *setup.core.profiles.borrow_mut() = vec![
        with_key("000000000000000000000000000000b1", "Pi", &key.id),
        build_box(),
        with_key("000000000000000000000000000000b2", "Agent VM", &key.id),
        with_key(
            "000000000000000000000000000000b3",
            "Old",
            "0".repeat(32).as_str(),
        ),
    ];
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.key_users, ["Agent VM", "Pi"]);
}

#[gpui::test]
fn the_key_for_the_vault_opens_it_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let active = setup.active();

    setup.cx.simulate_keystrokes("ctrl-shift-k");
    setup.cx.run_until_parked();
    assert!(vault_view(&mut setup).is_some());

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert_eq!(vault_view(&mut setup), None);
    assert_eq!(setup.active(), active);
    assert!(setup.cx.debug_bounds("vault-page").is_none());
}

#[gpui::test]
fn setting_the_vault_up_hands_the_master_password_to_the_core_and_to_nobody_else(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.vault.set(Some(VaultStatus::NotSetUp));
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::NotSetUp)
    );
    setup.core.take();

    type_into_vault_field(&mut setup, "vault-master", MASTER);
    type_into_vault_field(&mut setup, "vault-master-again", MASTER);
    press(&mut setup, "vault-set-up");

    let asked = setup.core.take();
    assert_eq!(
        asked.first(),
        Some(&Request::SetUpVault {
            master: SecretText::new(MASTER.to_owned()),
        }),
        "{asked:?}"
    );
    // Once, and what is printed of it shows nothing.
    let set_ups = asked
        .iter()
        .filter(|request| matches!(request, Request::SetUpVault { .. }))
        .count();
    assert_eq!(set_ups, 1);
    assert!(!format!("{asked:?}").contains(MASTER));
    // The page shows the vault as it stands now: open.
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Unlocked)
    );
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn the_vault_is_opened_with_its_master_password_and_locked_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.core.take();

    // A wrong master password: the page says so at the field, the vault
    // stays locked, and the bar at the bottom has nothing to add.
    type_into_vault_field(&mut setup, "vault-master", "not-the-master-password");
    press(&mut setup, "vault-unlock");
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert!(matches!(
        setup.core.take()[..],
        [Request::UnlockVault { .. }, Request::VaultLocking {}]
    ));
    assert!(setup.cx.debug_bounds("vault-problem").is_some());
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Locked)
    );
    assert_eq!(notice_of(&mut setup), None);

    type_into_vault_field(&mut setup, "vault-master", MASTER);
    press(&mut setup, "vault-unlock");
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Unlocked)
    );
    assert!(setup.cx.debug_bounds("vault-problem").is_none());
    setup.core.take();

    press(&mut setup, "vault-lock");
    assert_eq!(setup.core.take().first(), Some(&Request::LockVault {}));
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Locked)
    );
}

#[gpui::test]
fn a_secret_is_deleted_on_the_vault_page_after_the_second_step(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    setup.core.kept.borrow_mut().push(KeptSecret {
        profile: build_box().id,
        slot: SecretSlot::Login,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.core.take();

    press(&mut setup, "vault-delete-0");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    press(&mut setup, "vault-delete-yes-0");

    assert_eq!(
        setup.core.take().first(),
        Some(&Request::ForgetSecret {
            profile: build_box().id,
            slot: SecretSlot::Login,
        })
    );
    assert_eq!(*setup.core.kept.borrow(), []);
    assert_eq!(vault_view(&mut setup).map(|view| view.kept), Some(vec![]));
    assert!(setup.cx.debug_bounds("vault-row-0").is_none());
}

#[gpui::test]
fn what_was_typed_into_the_vault_page_is_gone_when_the_page_is_left(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    type_into_vault_field(&mut setup, "vault-master", "half-typed");
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.vault_page().cloned())
        .expect("the page is shown")
        .downgrade();

    // Another page takes its place: the page with what was typed is not
    // kept behind it.
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert_eq!(vault_view(&mut setup), None);
    setup.cx.run_until_parked();
    assert!(page.upgrade().is_none(), "the page is still alive");

    // Coming back, it asks the core anew and starts empty.
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Locked)
    );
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

#[gpui::test]
fn the_page_vault_is_told_the_ways_into_the_vault_and_what_the_key_says(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.ways.borrow_mut() = vec![master_way(), desk_key()];
    setup.core.key.set(Some(READY));

    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);

    // The name of the vault and its ways come with its state.
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.status, Some(VaultStatus::Locked));
    assert_eq!(view.name, VAULT);
    assert_eq!(view.ways, [master_way(), desk_key()]);
    // A locked vault with a key as a way in: the page asked what the key
    // says, and was told.
    assert_eq!(view.key, Some(READY));
    let asked = setup.core.requests.borrow().clone();
    let times = |wanted: Request| asked.iter().filter(|request| **request == wanted).count();
    assert!(times(Request::VaultWays {}) >= 1, "{asked:?}");
    assert_eq!(times(Request::HardwareKey {}), 1, "{asked:?}");
    // The ways are on the page, with what the key can do.
    assert!(painted(&mut setup, "vault-way-0") && painted(&mut setup, "vault-way-1"));
    assert!(painted(&mut setup, "vault-way-open-1"));

    // The ways are asked for again whenever the page is told how the vault
    // stands: after it was opened, they are those of the open vault.
    setup.core.requests.borrow_mut().clear();
    type_into_vault_field(&mut setup, "vault-master", MASTER);
    press(&mut setup, "vault-unlock");
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Unlocked));
    let asked = setup.core.requests.borrow().clone();
    assert!(asked.contains(&Request::VaultWays {}), "{asked:?}");
    assert!(painted(&mut setup, "vault-way-remove-1"));
    assert!(painted(&mut setup, "vault-add-key"));
}

#[gpui::test]
fn a_locked_vault_without_a_key_as_a_way_in_has_no_key_asked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.ways.borrow_mut() = vec![master_way()];
    setup.core.key.set(Some(READY));

    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);

    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ways, [master_way()]);
    // A key could do nothing there: none is asked, and the page knows
    // nothing of one.
    assert_eq!(view.key, None);
    let asked = setup.core.requests.borrow().clone();
    assert!(!asked.contains(&Request::HardwareKey {}), "{asked:?}");
    assert!(painted(&mut setup, "vault-change-password"));
}

#[gpui::test]
fn the_vault_is_opened_with_a_hardware_key_and_what_the_key_said_reaches_the_page(
    cx: &mut TestAppContext,
) {
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way(), desk_key()]);
    let unlock = || Request::UnlockVaultWithKey {
        way: DESK.to_owned(),
        pin: typed(PIN),
        confirmed: false,
    };

    // The form asks the key how it stands. Nothing with a PIN goes out.
    press(&mut setup, "vault-way-open-1");
    assert_eq!(setup.core.take(), [Request::HardwareKey {}]);

    // The key says that the PIN is wrong.
    *setup.core.key_answer.borrow_mut() = Some(Response::KeyRefused {
        why: KeyRefusal::WrongPin,
        tries: Some(7),
    });
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-open-with-key");
    // The PIN went out once, and after the key's answer the key was asked
    // how it stands: nothing else, and nothing a second time.
    let asked = setup.core.take();
    assert_eq!(asked, [unlock(), Request::HardwareKey {}]);
    assert!(!format!("{asked:?}").contains(PIN), "{asked:?}");
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("The key says that this PIN is wrong. Tries left on the key: 7.")
    );
    // The page says it at the key; the bar at the bottom has nothing to
    // add.
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));

    // The right PIN and a touch: the vault is open, and the form is gone.
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-open-with-key");
    assert_eq!(setup.core.take().first(), Some(&unlock()));
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Unlocked));
    assert!(!painted(&mut setup, "vault-form-key-unlock"));
    assert_eq!(vault_problem(&mut setup), None);
}

#[gpui::test]
fn each_answer_to_an_attempt_at_the_key_reaches_the_page_in_its_own_words(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way(), desk_key()]);
    press(&mut setup, "vault-way-open-1");

    let error = |code| Response::Error {
        code,
        message: "the core's own words".into(),
    };
    let cases = [
        // Mimir held the PIN back.
        (
            Response::KeyHeld {
                why: KeyHeld::Reserve,
                tries: Some(3),
            },
            "Mimir sent no PIN: only the reserve is left on the key. No try is gone. Tries left \
             on the key: 3.",
            false,
        ),
        // Another request is at the key.
        (
            error(ErrorCode::Busy),
            "Another request is at the hardware key. Wait for its answer, then try again.",
            false,
        ),
        // The key answered, and is no key of this vault.
        (
            error(ErrorCode::WrongSecret),
            "The key answered, but it is not a key of this vault.",
            false,
        ),
        // What the page has no words of its own for: it says that it did
        // not work, and the bar at the bottom says what the core said.
        (error(ErrorCode::Invalid), "That did not work.", true),
    ];
    for (answer, words, at_the_bottom) in cases {
        *setup.core.key_answer.borrow_mut() = Some(answer);
        type_into_vault_field(&mut setup, "vault-pin", PIN);
        press(&mut setup, "vault-open-with-key");

        assert_eq!(vault_problem(&mut setup).as_deref(), Some(words));
        let notice = notice_of(&mut setup);
        assert_eq!(notice.is_some(), at_the_bottom, "{words}: {notice:?}");
        assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));
        // The PIN went out once.
        let sent = setup
            .core
            .take()
            .iter()
            .filter(|request| matches!(request, Request::UnlockVaultWithKey { .. }))
            .count();
        assert_eq!(sent, 1, "{words}");
    }
    let notice = notice_of(&mut setup).unwrap_or_default();
    assert!(notice.contains("the core's own words"), "{notice}");
}

#[gpui::test]
fn a_hardware_key_is_added_with_a_proof_and_the_new_way_is_listed(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, vec![master_way()]);

    // The form asks the key how it stands, and nothing else.
    press(&mut setup, "vault-add-key");
    assert_eq!(setup.core.take(), [Request::HardwareKey {}]);

    // A proof that is none: the page says so at its field, and no way is
    // added.
    type_into_vault_field(&mut setup, "vault-key-name", "Desk key");
    type_into_vault_field(&mut setup, "vault-proof-master", "not-the-master-password");
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-add-this-key");
    let asked = setup.core.take();
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert!(
        matches!(
            asked[..],
            [Request::AddVaultKey { .. }, Request::VaultLocking {}]
        ),
        "{asked:?}"
    );
    assert!(
        !format!("{asked:?}").contains("not-the-master"),
        "{asked:?}"
    );
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("This is not the master password of the vault. Nothing was changed.")
    );
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(setup.core.ways.borrow().len(), 1);

    // With the master password the request carries everything the core
    // needs, once.
    type_into_vault_field(&mut setup, "vault-key-name", "Desk key");
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-add-this-key");
    let asked = setup.core.take();
    assert_eq!(
        asked.first(),
        Some(&Request::AddVaultKey {
            proof: by_master(),
            name: "Desk key".to_owned(),
            pin: typed(PIN),
            confirmed: false,
        }),
        "{asked:?}"
    );
    let added = asked
        .iter()
        .filter(|request| matches!(request, Request::AddVaultKey { .. }))
        .count();
    assert_eq!(added, 1);
    // The page lists the ways as the core names them now, and says what
    // was done.
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ways.len(), 2);
    assert_eq!(view.ways[1].name, "Desk key");
    assert!(painted(&mut setup, "vault-way-1"));
    assert!(!painted(&mut setup, "vault-form-add-key"));
    assert!(painted(&mut setup, "vault-done"));
    assert_eq!(vault_problem(&mut setup), None);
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

#[gpui::test]
fn the_page_vault_says_which_touch_the_key_waits_for_when_the_core_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, vec![master_way()]);
    press(&mut setup, "vault-add-key");
    // Nothing is at the key: a word of the core about it changes nothing.
    setup.event(Event::KeyWaits {});
    assert_eq!(vault_touch(&mut setup), None);

    // The key is asked, and nobody touches it yet.
    setup.core.key_hangs.set(true);
    type_into_vault_field(&mut setup, "vault-key-name", "Desk key");
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-add-this-key");
    assert_eq!(
        vault_touch(&mut setup),
        Some((None, "Touch the key as soon as it blinks.".to_owned()))
    );
    assert!(painted(&mut setup, "vault-touch") && !painted(&mut setup, "vault-touch-count"));

    // The core says each time a PIN goes to the key; the page counts.
    setup.event(Event::KeyWaits {});
    assert_eq!(
        vault_touch(&mut setup)
            .and_then(|(count, _)| count)
            .as_deref(),
        Some("Touch 1 of 2")
    );
    setup.event(Event::KeyWaits {});
    assert_eq!(
        vault_touch(&mut setup),
        Some((
            Some("Touch 2 of 2".to_owned()),
            "Touch the key once more: it blinks again.".to_owned()
        ))
    );
    assert!(painted(&mut setup, "vault-touch-count"));
    // Nothing of it is for the program in a pane.
    assert!(setup
        .core
        .take()
        .iter()
        .all(|request| !matches!(request, Request::Input { .. })));

    // The page is left: the word of the core goes nowhere and harms
    // nothing.
    setup.cx.simulate_keystrokes("escape");
    setup.event(Event::KeyWaits {});
    assert_eq!(vault_touch(&mut setup), None);
}

#[gpui::test]
fn a_way_is_removed_with_a_proof_and_a_way_the_core_keeps_is_said_to_stay(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, vec![master_way(), desk_key()]);
    let remove = || Request::RemoveVaultWay {
        proof: by_master(),
        way: DESK.to_owned(),
    };

    press(&mut setup, "vault-way-remove-1");
    assert_eq!(setup.core.take(), [], "the first click only asks");

    // The core keeps the way: too few would be left. The page says what
    // would be left and what a vault needs.
    setup.core.too_few_ways.set(true);
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    press(&mut setup, "vault-remove-yes");
    assert_eq!(setup.core.take(), [remove()]);
    let said = vault_problem(&mut setup).unwrap_or_default();
    assert!(said.contains("the master password"), "{said}");
    assert!(said.contains("at least two other ways in"), "{said}");
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(setup.core.ways.borrow().len(), 2);
    assert!(painted(&mut setup, "vault-form-remove"));

    // This time the core removes it, and the page lists what is left.
    setup.core.too_few_ways.set(false);
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    press(&mut setup, "vault-remove-yes");
    assert_eq!(setup.core.take().first(), Some(&remove()));
    assert_eq!(*setup.core.ways.borrow(), [master_way()]);
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ways, [master_way()]);
    assert!(!painted(&mut setup, "vault-way-1"));
    assert!(!painted(&mut setup, "vault-form-remove"));
}

#[gpui::test]
fn the_master_password_is_changed_with_the_old_one_and_the_new_one(cx: &mut TestAppContext) {
    // The vault stays locked for this.
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way()]);
    let new = "another-master-password";

    press(&mut setup, "vault-change-password");
    assert_eq!(setup.core.take(), [], "the first click only asks");

    // An old one that is wrong is said at its field.
    type_into_vault_field(&mut setup, "vault-old", "not-the-master-password");
    type_into_vault_field(&mut setup, "vault-new", new);
    type_into_vault_field(&mut setup, "vault-new-again", new);
    press(&mut setup, "vault-change");
    let asked = setup.core.take();
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert!(
        matches!(
            asked[..],
            [
                Request::ChangeMasterPassword { .. },
                Request::VaultLocking {}
            ]
        ),
        "{asked:?}"
    );
    assert!(!format!("{asked:?}").contains(new), "{asked:?}");
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("This is not the master password of the vault.")
    );
    assert_eq!(notice_of(&mut setup), None);

    type_into_vault_field(&mut setup, "vault-old", MASTER);
    type_into_vault_field(&mut setup, "vault-new", new);
    type_into_vault_field(&mut setup, "vault-new-again", new);
    press(&mut setup, "vault-change");
    assert_eq!(
        setup.core.take().first(),
        Some(&Request::ChangeMasterPassword {
            old: typed(MASTER),
            new: typed(new),
        })
    );
    // The form is gone, the page says what was done, and the vault is as
    // locked as it was.
    assert!(!painted(&mut setup, "vault-form-change"));
    assert!(painted(&mut setup, "vault-done"));
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));
    assert_eq!(vault_problem(&mut setup), None);
}

#[gpui::test]
fn the_vault_is_deleted_only_with_a_proof_and_its_name(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    setup.core.kept.borrow_mut().push(KeptSecret {
        profile: build_box().id,
        slot: SecretSlot::Login,
    });
    *setup.core.ways.borrow_mut() = vec![master_way()];
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.core.take();
    let delete = |proof: &str| Request::DeleteVault {
        proof: VaultProof::Master {
            master: typed(proof),
        },
        name: VAULT.to_owned(),
    };

    press(&mut setup, "vault-delete-vault");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    // Without the name there is no action that deletes.
    type_into_vault_field(&mut setup, "vault-proof-master", "not-the-master-password");
    assert!(!painted(&mut setup, "vault-delete-vault-yes"));
    type_into_vault_field(&mut setup, "vault-delete-name-field", VAULT);

    // A proof that is none: nothing is deleted, and the page says so.
    press(&mut setup, "vault-delete-vault-yes");
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert_eq!(
        setup.core.take(),
        [delete("not-the-master-password"), Request::VaultLocking {}]
    );
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("This is not the master password of the vault. Nothing was changed.")
    );
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));
    assert_eq!(setup.core.kept.borrow().len(), 1);

    // With the proof and the name the core deletes the vault, and the
    // page shows that there is none any more.
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    type_into_vault_field(&mut setup, "vault-delete-name-field", VAULT);
    press(&mut setup, "vault-delete-vault-yes");
    assert_eq!(setup.core.take().first(), Some(&delete(MASTER)));
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::NotSetUp));
    assert_eq!(vault_view(&mut setup).map(|view| view.kept), Some(vec![]));
    assert_eq!(*setup.core.kept.borrow(), []);
    assert!(painted(&mut setup, "vault-done"));
    assert!(!painted(&mut setup, "vault-form-delete"));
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

#[gpui::test]
fn the_sidebar_lists_the_profiles_without_a_pane_and_choosing_one_connects(
    cx: &mut TestAppContext,
) {
    let mut setup = with_two_profiles(cx);
    // By name, or by user and host where there is no name.
    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["Build box", "deploy@staging.example.org"]
    );

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: build_box().id,
        },
    );

    // One step from the sidebar: the page "SSH" is not needed for it.
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
        }]
    );
    assert!(!ssh_shown(&mut setup));
    setup.announce(3);
    assert_eq!(setup.active(), Some(PaneId(3)));
    // The host has a pane now and stands with the hosts; only the other
    // profile is left among those without one.
    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["deploy@staging.example.org"]
    );
    let hosts: Vec<String> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|host| host.host.clone())
            .collect()
    });
    assert!(hosts.contains(&"Build box".to_owned()), "{hosts:?}");
}

#[gpui::test]
fn a_profile_is_back_among_those_without_a_pane_when_its_last_pane_is_gone(
    cx: &mut TestAppContext,
) {
    let mut setup = with_two_profiles(cx);
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: build_box().id,
        },
    );
    setup.announce(3);
    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["deploy@staging.example.org"]
    );

    // Its shell ends: the pane closes, and the host has none any more.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(0),
    });
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["Build box", "deploy@staging.example.org"]
    );
}

#[gpui::test]
fn asking_twice_to_connect_before_the_core_answers_opens_one_pane(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    setup.core.host_pane_hangs.set(true);
    let ask = SidebarEvent::ConnectRequested {
        profile: build_box().id,
    };

    // Enter held down asks again and again.
    choose_in_sidebar(&mut setup, ask.clone());
    choose_in_sidebar(&mut setup, ask.clone());
    choose_in_sidebar(&mut setup, ask);

    let asked = setup.core.take();
    assert_eq!(asked.len(), 1, "{asked:?}");
    // Another profile is not held up by that.
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: staging().id,
        },
    );
    assert_eq!(setup.core.take().len(), 1);
}

#[gpui::test]
fn the_sidebar_follows_the_profiles_the_core_keeps(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    // A profile is deleted on the page "SSH": it leaves the sidebar too.
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.profiles.borrow_mut().remove(0);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();

    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["deploy@staging.example.org"]
    );
    // A profile that is not there cannot be connected to.
    setup.core.take();
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: build_box().id,
        },
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn what_was_typed_into_a_profile_is_still_there_after_another_page(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "host", "half.typed");

    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert!(!ssh_shown(&mut setup));
    assert!(settings_shown(&mut setup));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    assert!(ssh_shown(&mut setup));
    assert!(!settings_shown(&mut setup));
    assert_eq!(ssh_field(&mut setup, SshField::Host), "half.typed");
}

#[gpui::test]
fn choosing_a_pane_in_the_sidebar_leaves_the_ssh_page(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));

    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(setup.cx.debug_bounds("ssh-page").is_none());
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

#[gpui::test]
fn connect_opens_a_pane_on_the_host_of_the_profile(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();
    let id = build_box().id;

    press(&mut setup, "ssh-connect-0");

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
        }]
    );
    setup.announce(3);
    // The pane is to be seen and has the keyboard; the page made room.
    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert!(setup.pane_bounds(3).size.width > px(0.));
    // The sidebar lists it under its host, after this machine's panes.
    let hosts = hosts_of_the_sidebar(&mut setup);
    assert_eq!(hosts.len(), 2, "{hosts:?}");
    assert_eq!(hosts[0].1, [1, 2]);
    assert_eq!(hosts[1], ("Build box".to_owned(), vec![3]));
    // What is typed goes to the program on the host.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(3),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_connection_that_cannot_be_started_is_said_and_the_page_stays(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.opening_fails.set(true);

    press(&mut setup, "ssh-connect-0");

    assert!(ssh_shown(&mut setup));
    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    assert!(notice
        .expect("the user is told")
        .contains("ssh was not found"));
    // The profile can be tried again.
    let connecting = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        page.rows()[0].connecting
    });
    assert!(!connecting);
}

#[gpui::test]
fn the_panes_of_a_host_leave_the_sidebar_with_the_last_of_them(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(3);
    assert_eq!(hosts_of_the_sidebar(&mut setup).len(), 2);

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    let hosts = hosts_of_the_sidebar(&mut setup);
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    assert_eq!(hosts[0].1, [1, 2]);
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

#[gpui::test]
fn a_pane_on_a_host_whose_connection_failed_stays_and_says_how_it_ended(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"dev@10.0.0.5: Permission denied (publickey).\r\n".to_vec(),
    });

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    // Nothing is closed: what ssh said is the only place that says why.
    assert_eq!(setup.core.take(), []);
    assert!(setup.pane_bounds(3).size.width > px(0.));
    assert!(setup.row(3, 0).contains("Permission denied"));
    // The sidebar says that it has ended, and how.
    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    assert!(label.contains("255"), "{label}");
    // Closing it is the user's, with the key for it.
    setup.cx.dispatch_action(ClosePane);
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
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

#[gpui::test]
fn a_pane_whose_connection_was_not_made_says_in_mimirs_words_what_happened_and_what_to_do(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let failure = ConnectFailure::LoginRefused {
        methods: vec![AuthMethod::PublicKey],
        way: SshAuth::Key,
    };
    not_reached(
        &mut setup,
        b"dev@10.0.0.5: Permission denied (publickey).\r\n",
        failure.clone(),
    );

    // Mimir's own words, as the texts in the language of the window have
    // them: what happened, what the host allows, what to do, and that
    // ssh's words stand below.
    let shown = unreached_words(&mut setup, 3).expect("Mimir's words are shown");
    let expected = mimir_ui::connect_failure::words(&failure, "en").lines();
    assert_eq!(shown, expected);
    assert_eq!(
        shown[0],
        mimir_ui::text("connect_failure.login_refused", "en")
    );
    assert!(
        shown.iter().all(|line| !line.starts_with("ssh:")),
        "{shown:?}"
    );
    // In the pane, between its header and its terminal.
    let line = setup
        .cx
        .debug_bounds("pane-unreached-3")
        .expect("the line is painted");
    let header = setup.header_bounds(3);
    let pane = setup.pane_bounds(3);
    assert!(
        line.top() >= header.bottom() - px(1.),
        "{line:?} {header:?}"
    );
    assert!(line.bottom() <= pane.bottom(), "{line:?} {pane:?}");
    // ssh's own words are still in the pane as they were.
    assert!(setup.row(3, 0).contains("Permission denied"));
    // The pane stands and nothing goes to the core.
    assert_eq!(setup.core.take(), []);
    // The other panes say nothing of the kind.
    assert_eq!(unreached_words(&mut setup, 1), None);
    assert!(setup.cx.debug_bounds("pane-unreached-1").is_none());

    // The words go with the pane.
    setup.cx.dispatch_action(ClosePane);
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert_eq!(unreached_words(&mut setup, 3), None);
}

#[gpui::test]
fn a_host_key_that_changed_is_said_with_the_fingerprint_and_nothing_to_accept_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let fingerprint = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";
    let failure = ConnectFailure::HostKeyChanged {
        fingerprint: HostKeyFingerprint::parse(fingerprint),
    };
    not_reached(
        &mut setup,
        b"@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
          Host key verification failed.\r\n",
        failure.clone(),
    );

    let shown = unreached_words(&mut setup, 3).expect("Mimir's words are shown");
    assert_eq!(
        shown,
        mimir_ui::connect_failure::words(&failure, "en").lines()
    );
    assert!(
        shown.iter().any(|line| line.contains(fingerprint)),
        "{shown:?}"
    );
    assert!(setup
        .cx
        .debug_bounds("pane-unreached-fingerprint-3")
        .is_some());
    // Refusing is all there is: no button in the line, nothing sent, and
    // nothing put into the clipboard.
    assert!(setup.cx.debug_bounds("pane-unreached-button-3").is_none());
    assert_eq!(setup.core.take(), []);
    assert_eq!(setup.cx.read_from_clipboard(), None);
}

/// In a small pane the words take at most half of it, so that what ssh
/// said stays in view below them.
#[gpui::test]
fn the_words_about_a_failed_connection_take_at_most_half_of_a_small_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let failure = ConnectFailure::HostKeyChanged {
        fingerprint: HostKeyFingerprint::parse(
            "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s",
        ),
    };
    not_reached(&mut setup, b"Host key verification failed.\r\n", failure);
    setup.cx.simulate_resize(gpui::size(px(500.), px(320.)));
    setup.cx.run_until_parked();
    let pane = setup.pane_bounds(3);
    let words = setup
        .cx
        .debug_bounds("pane-unreached-3")
        .expect("Mimir's words are shown");
    assert!(
        f32::from(words.size.height) <= f32::from(pane.size.height) / 2. + 1.,
        "{words:?} in {pane:?}"
    );
}

#[gpui::test]
fn a_program_on_the_host_that_ended_badly_gets_no_words_about_the_connection(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"dev@10.0.0.5: Permission denied (publickey).\r\n".to_vec(),
    });

    // The core says nothing about the connection: it stood.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    assert_eq!(unreached_words(&mut setup, 3), None);
    assert!(setup.cx.debug_bounds("pane-unreached-3").is_none());
}

#[gpui::test]
fn a_pane_on_a_host_that_was_left_in_good_order_closes_like_any_other(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(0),
    });

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
}

#[gpui::test]
fn a_pane_whose_session_on_the_host_is_over_closes_like_any_other(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    // tmux does not say how the program of a session ended; that it has
    // ended is all there is to know.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Unknown,
    });

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
}

#[gpui::test]
fn a_pane_that_lost_the_way_to_its_session_stays_and_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"\r\nlost the tmux session: its client ended\r\n".to_vec(),
    });

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Lost,
    });

    // Nothing is closed: closing would end a session that still runs.
    assert_eq!(setup.core.take(), []);
    assert!(setup.pane_bounds(3).size.width > px(0.));
    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    let plain = &rows.iter().find(|(pane, _)| *pane == 1).expect("listed").1;
    assert_ne!(label, plain, "the sidebar says that this pane is cut off");
    assert!(!label.contains("ended"), "{label}");
}

#[gpui::test]
fn closing_a_pane_that_lost_its_session_says_that_the_session_runs_on(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);

    // The user closes the pane: that ends nothing on the host.
    setup.cx.dispatch_action(ClosePane);
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    // Nobody is left thinking the program is gone with its pane: the
    // window names the session and the host it runs on.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains(SESSION_ON_HOST), "{notice}");
    assert!(notice.contains("Build box"), "{notice}");
    // It is something to know, not something that went wrong; what the
    // window said when the pane was cut off has made room for it.
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_that_is_closed_with_its_session_says_nothing_about_a_session_that_runs_on(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    // The way to the session stands: closing the pane ends the session.
    setup.cx.dispatch_action(ClosePane);
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_lost_pane_that_is_taken_up_again_says_nothing_about_a_session_left_behind(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);

    // Enter takes the session up again: a new pane takes the place of the
    // old one, which goes without a word about a session that runs on.
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();
    setup.announce(4);
    setup.event(Event::PaneKept {
        pane: PaneId(4),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: true,
    });
    // The core closes the lost pane, as the window asked it to.
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    let notice = notice_of(&mut setup).unwrap_or_default();
    assert!(!notice.contains(SESSION_ON_HOST), "{notice}");
    assert!(!notice.contains("without a pane"), "{notice}");
}

#[gpui::test]
fn a_pane_without_a_session_stays_when_nobody_says_how_it_ended(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Unknown,
    });

    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_local_pane_that_did_not_get_into_its_session_stays_with_the_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::Output {
        pane: PaneId(2),
        bytes: b"cannot start the tmux session: no server\r\n".to_vec(),
    });

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Lost,
    });

    // The reason is in the pane and nowhere else.
    assert_eq!(setup.core.take(), []);
    assert!(setup.row(2, 0).contains("cannot start"));
}

#[gpui::test]
fn a_local_pane_whose_program_failed_still_closes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(1),
    });

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(2) }]);
}

#[gpui::test]
fn a_pane_on_a_host_that_cannot_keep_its_session_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // `tmux` is on for a new profile, and the page says what that is for.
    assert!(build_box().tmux);
    connect_to_build_box(&mut setup);
    assert_eq!(notice_of(&mut setup), None, "nothing is known yet");

    // The host has no tmux: the pane works, and ends with the connection.
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("tmux"), "{notice}");
    // It says which host, in the words the sidebar uses for it.
    assert!(notice.contains(&build_box().label()), "{notice}");
}

#[gpui::test]
fn a_host_that_keeps_no_session_is_named_also_if_that_is_heard_first(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    // The core's word about the pane overtakes its answer to the request:
    // the window does not know yet whose pane that is.
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });
    assert_eq!(notice_of(&mut setup), None);

    press(&mut setup, "ssh-connect-0");
    setup.announce(3);

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("tmux"), "{notice}");
}

#[gpui::test]
fn a_pane_that_is_kept_in_a_session_on_its_host_needs_no_word(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_profile_that_asks_for_no_session_is_not_told_that_it_has_none(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(SshProfile {
        tmux: false,
        ..build_box()
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(3);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    assert_eq!(notice_of(&mut setup), None);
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

#[gpui::test]
fn a_host_without_tmux_is_offered_the_exact_command_with_its_name(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    build_box_without_tmux(&mut setup, Some(apt_offer()));

    assert_eq!(setup.core.tmux_offers_asked.get(), 1);
    assert_eq!(
        tmux_offer_of(&mut setup),
        Some((
            PaneId(3),
            build_box().label(),
            Some("sudo apt-get install tmux".to_owned())
        ))
    );
    // The window shows it, with the command and both answers.
    for shown in [
        "tmux-offer",
        "tmux-offer-command",
        "tmux-offer-install",
        "tmux-offer-decline",
    ] {
        assert!(setup.cx.debug_bounds(shown).is_some(), "{shown}");
    }
    // Asking installs nothing.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn going_on_without_tmux_closes_the_offer_and_sends_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));

    press(&mut setup, "tmux-offer-decline");

    assert_eq!(tmux_offer_of(&mut setup), None);
    assert!(setup.cx.debug_bounds("tmux-offer").is_none());
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn installing_asks_the_core_to_install_tmux_for_that_pane_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));

    press(&mut setup, "tmux-offer-install");

    assert_eq!(
        setup.core.take(),
        [Request::InstallTmux { pane: PaneId(3) }]
    );
    // The yes was for this one time: the offer is gone.
    assert_eq!(tmux_offer_of(&mut setup), None);
    // Under what was said about the host first, the window says where the
    // command runs and what a new pane on that host gets.
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    setup.cx.run_until_parked();
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains(&build_box().label()), "{note}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn copying_puts_exactly_the_offered_command_on_the_clipboard_and_sends_nothing(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));
    let offered = tmux_offer_of(&mut setup)
        .and_then(|(_, _, command)| command)
        .expect("a command is offered");

    press(&mut setup, "tmux-offer-copy");

    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(offered.as_str()));
    // Nothing is typed and nothing installed: the user pastes it.
    assert_eq!(setup.core.take(), []);
    // The offer stays until the user goes on without tmux.
    assert!(tmux_offer_of(&mut setup).is_some());
}

#[gpui::test]
fn an_install_the_core_refused_is_said_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));
    *setup.core.install_fails.borrow_mut() =
        Some("the shell of the pane does not wait at its prompt".to_owned());

    press(&mut setup, "tmux-offer-install");

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("does not wait at its prompt"), "{notice}");
    assert!(notice.contains(&build_box().label()), "{notice}");
    assert!(says_a_failure(&mut setup));
}

#[gpui::test]
fn without_a_command_the_offer_has_nothing_to_install(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    build_box_without_tmux(
        &mut setup,
        Some(mimir_proto::TmuxOffer {
            kind: mimir_proto::TmuxLack::Missing,
            manager: None,
            command: None,
        }),
    );

    assert_eq!(
        tmux_offer_of(&mut setup),
        Some((PaneId(3), build_box().label(), None))
    );
    assert!(setup.cx.debug_bounds("tmux-offer-install").is_none());
    assert!(setup.cx.debug_bounds("tmux-offer-copy").is_none());
    assert!(setup.cx.debug_bounds("tmux-offer-command").is_none());
    press(&mut setup, "tmux-offer-decline");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_host_the_core_offers_nothing_for_shows_no_offer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    build_box_without_tmux(&mut setup, None);

    assert_eq!(setup.core.tmux_offers_asked.get(), 1);
    assert_eq!(tmux_offer_of(&mut setup), None);
    assert!(setup.cx.debug_bounds("tmux-offer").is_none());
    // What the window said about the host stays.
    assert!(notice_of(&mut setup).is_some());
}

#[gpui::test]
fn a_profile_that_asks_for_no_session_is_offered_no_tmux(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.tmux_offer.borrow_mut() = Some(apt_offer());
    setup.core.profiles.borrow_mut().push(SshProfile {
        tmux: false,
        ..build_box()
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(3);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    assert_eq!(setup.core.tmux_offers_asked.get(), 0);
    assert_eq!(tmux_offer_of(&mut setup), None);
}

#[gpui::test]
fn the_offer_goes_with_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(tmux_offer_of(&mut setup), None);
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

#[gpui::test]
fn a_session_on_a_host_from_the_last_run_gets_its_pane_back_where_it_stood(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![build_box()],
    );

    // The pane is asked for by the name of its session, for its profile.
    let asked = setup.core.take();
    assert!(
        asked.contains(&Request::OpenSshPane {
            profile: build_box().id,
            session: Some(SESSION_ON_HOST.to_owned()),
            columns: 80,
            rows: 24,
            for_client: false,
        }),
        "{asked:?}"
    );
    setup.announce(1);
    setup.announce(2);

    // The local pane is 1, the one on the host 2: it stands at the left,
    // where the last run had it, and the next layout names it again.
    assert_eq!(setup.shape(), "[2 1]");
    assert_eq!(
        sessions_shape(&layout_of(&mut setup).tree),
        format!("[{SESSION_ON_HOST} pane-1]")
    );
    // The sidebar has it under its host, and nothing says that anything
    // went wrong.
    let hosts: Vec<String> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|group| group.host.clone())
            .collect()
    });
    assert!(
        hosts.iter().any(|host| host.contains("Build box")),
        "{hosts:?}"
    );
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_pane_on_a_host_that_was_isolated_is_isolated_again_before_anybody_can_ask(
    cx: &mut TestAppContext,
) {
    let layout = mimir_ui::layout::Layout {
        isolated: vec![SESSION_ON_HOST.to_owned()],
        ..layout_with_host()
    };

    let mut setup =
        open_with_host_sessions(cx, layout, vec![left_on_build_box()], vec![build_box()]);

    // Known from the answer of the core, before the pane is even shown.
    assert_eq!(isolated(&mut setup), [2]);
    setup.announce(1);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
}

#[gpui::test]
fn a_pane_that_came_back_to_a_session_that_was_gone_says_that_it_was_started_anew(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![build_box()],
    );
    setup.announce(1);
    setup.announce(2);
    let plain = label_of(&mut setup, 2);

    // The host lost the session; the pane has a new one of that name.
    setup.event(Event::PaneKept {
        pane: PaneId(2),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    let label = label_of(&mut setup, 2);
    assert_ne!(label, plain);
    assert!(label.contains("anew"), "{label}");
    // Until the pane is used: then the user has seen it.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(label_of(&mut setup, 2), plain);
}

#[gpui::test]
fn a_pane_that_came_back_to_its_program_needs_no_word(cx: &mut TestAppContext) {
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![build_box()],
    );
    setup.announce(1);
    setup.announce(2);
    let plain = label_of(&mut setup, 2);

    setup.event(Event::PaneKept {
        pane: PaneId(2),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: true,
    });

    assert_eq!(label_of(&mut setup, 2), plain);
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_new_pane_on_a_host_is_not_said_to_be_started_anew(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let plain = label_of(&mut setup, 3);

    // A session that was just made for a pane the user just opened.
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    assert_eq!(label_of(&mut setup, 3), plain);
    // The layout names the pane by its session from now on, so that the
    // next run finds its place.
    let tree = sessions_shape(&layout_of(&mut setup).tree);
    assert!(tree.contains(SESSION_ON_HOST), "{tree}");
}

#[gpui::test]
fn a_session_whose_profile_is_gone_is_not_asked_for_and_the_user_is_told(cx: &mut TestAppContext) {
    // The profile was deleted; the session is still remembered.
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        Vec::new(),
    );

    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::OpenSshPane { .. })),
        "{asked:?}"
    );
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains('1'), "{notice}");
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
    }
}

#[gpui::test]
fn enter_in_a_pane_that_lost_its_session_takes_the_session_up_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    let before = setup.shape();
    // The user is told that the session may run on and how to get back.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("Enter"), "{notice}");

    setup.cx.simulate_keystrokes("enter");

    // Not input for a program nobody can reach: a pane in the same
    // session is asked for, and the lost one is closed. Closing it ends
    // no session, there is no way to one.
    assert_eq!(
        setup.core.take(),
        [
            takes_up_on_build_box(),
            Request::ClosePane { pane: PaneId(3) }
        ]
    );
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    // The new pane stands where the lost one stood, under the same host.
    assert_eq!(setup.shape(), before.replace('3', "4"));
    assert!(!label_of(&mut setup, 4).contains("not reachable"));
    // The layout names the session once, by the pane that shows it now.
    let tree = sessions_shape(&layout_of(&mut setup).tree);
    assert_eq!(tree.matches(SESSION_ON_HOST).count(), 1, "{tree}");
}

#[gpui::test]
fn the_pane_that_takes_the_place_of_an_isolated_one_is_isolated_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [3]);
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");

    // From the answer of the core on, before the pane is even shown.
    assert!(
        isolated(&mut setup).contains(&4),
        "{:?}",
        isolated(&mut setup)
    );
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert_eq!(isolated(&mut setup), [4]);
}

#[gpui::test]
fn any_other_key_in_a_lost_pane_takes_nothing_up(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);

    setup.cx.simulate_keystrokes("x");

    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::OpenSshPane { .. })),
        "{asked:?}"
    );
}

#[gpui::test]
fn enter_in_a_pane_whose_first_connection_failed_takes_nothing_up(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    // `ssh` never got in: there is no session to come back to.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");

    let asked = setup.core.take();
    assert!(
        !asked.iter().any(|request| matches!(
            request,
            Request::OpenSshPane { .. } | Request::OpenPane { .. }
        )),
        "{asked:?}"
    );
}

#[gpui::test]
fn a_pane_whose_way_back_failed_can_try_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    setup.cx.simulate_keystrokes("enter");
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    setup.core.take();
    // The host is still not there: `ssh` gives up in the new pane.
    setup.event(Event::PaneExited {
        pane: PaneId(4),
        exit: Exit::Code(255),
    });
    assert_eq!(setup.core.take(), []);

    setup.cx.simulate_keystrokes("enter");

    assert_eq!(
        setup.core.take(),
        [
            takes_up_on_build_box(),
            Request::ClosePane { pane: PaneId(4) }
        ]
    );
}

#[gpui::test]
fn a_lost_pane_of_this_machine_comes_back_to_its_session_too(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    setup.core.take();
    // The tmux client of the pane was ended from outside; its session runs
    // on.
    setup.event(Event::PaneExited {
        pane: PaneId(1),
        exit: Exit::Lost,
    });
    assert_eq!(setup.core.take(), []);

    setup.cx.simulate_keystrokes("enter");

    assert_eq!(
        setup.core.take(),
        [
            Request::OpenPane {
                command: None,
                directory: None,
                session: Some("pane-1".to_owned()),
                columns: 80,
                rows: 24,
            },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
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

#[gpui::test]
fn a_session_on_a_host_that_no_pane_shows_stands_under_its_host(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert_eq!(setup.core.host_questions.get(), 0, "no host is reached yet");

    build_box_with_a_session_without_a_pane(&mut setup);

    // Asked once the connection stands: that is when a pane has its
    // session.
    assert!(setup.core.host_questions.get() >= 1);
    let listed = without_pane(&mut setup);
    let host = listed
        .iter()
        .find(|(host, _)| host.contains("Build box"))
        .expect("the host is listed");
    // The session the pane shows is not one without a pane.
    assert_eq!(host.1, [WITHOUT_PANE]);
    // This machine has none.
    assert!(listed
        .iter()
        .filter(|(host, _)| !host.contains("Build box"))
        .all(|(_, sessions)| sessions.is_empty()));
}

#[gpui::test]
fn choosing_a_session_without_a_pane_opens_a_pane_for_it_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
    };

    // A held Enter asks more than once.
    choose_in_sidebar(&mut setup, chosen.clone());
    choose_in_sidebar(&mut setup, chosen);

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: false,
        }]
    );
    setup.announce(4);
    // It has a pane now, under the same host, and is no longer listed as
    // without one.
    assert!(without_pane(&mut setup)
        .iter()
        .all(|(_, sessions)| sessions.is_empty()));
    assert!(sidebar_of(&mut setup).0.iter().any(|(pane, _)| *pane == 4));
}

#[gpui::test]
fn a_session_whose_pane_is_on_its_way_is_not_asked_for_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // The host is slow: the answer of the core is not there yet when the
    // user asks again.
    setup.core.host_pane_hangs.set(true);
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
    };

    choose_in_sidebar(&mut setup, chosen.clone());
    choose_in_sidebar(&mut setup, chosen);

    let asked = setup.core.take();
    assert_eq!(asked.len(), 1, "{asked:?}");
    // And while it is on its way, it is not offered as a session without a
    // pane any more.
    assert!(without_pane(&mut setup)
        .iter()
        .all(|(_, sessions)| sessions.is_empty()));
}

#[gpui::test]
fn ending_a_session_without_a_pane_asks_the_core_and_looks_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    let asked_before = setup.core.host_questions.get();
    // The core ends it: afterwards the host has one session less.
    *setup.core.on_host.borrow_mut() = vec![SESSION_ON_HOST.to_owned()];

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );

    assert_eq!(
        setup.core.take(),
        [Request::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        }]
    );
    assert!(setup.core.host_questions.get() > asked_before);
    assert!(without_pane(&mut setup)
        .iter()
        .all(|(_, sessions)| sessions.is_empty()));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_session_that_could_not_be_ended_stays_listed_and_the_user_is_told_why(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    *setup.core.ending_fails.borrow_mut() =
        Some("there is no connection to the host of this profile".to_owned());

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("no connection"), "{notice}");
    let listed = without_pane(&mut setup);
    assert!(listed
        .iter()
        .any(|(_, sessions)| sessions == &[WITHOUT_PANE.to_owned()]));
}

#[gpui::test]
fn the_sessions_of_a_host_are_looked_at_again_when_one_of_its_panes_goes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // A second pane of the same host.
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(4);
    let asked_before = setup.core.host_questions.get();

    setup.event(Event::PaneClosed { pane: PaneId(4) });

    assert!(setup.core.host_questions.get() > asked_before);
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

#[gpui::test]
fn a_pane_on_a_host_without_a_session_says_so_where_it_is_named(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let local = label_of(&mut setup, 1);

    // The profile asks for none: known from the first moment.
    connect_without_a_session(&mut setup);

    let label = label_of(&mut setup, 3);
    assert!(label.contains("no session"), "{label}");
    // The header of the pane says the same as the sidebar.
    let header = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_label(PaneId(3)));
    assert_eq!(header.as_deref(), Some(label.as_str()));
    // A pane of this machine is no such pane.
    assert_eq!(label_of(&mut setup, 1), local);
    assert!(!local.contains("no session"));
}

#[gpui::test]
fn a_pane_says_that_it_has_no_session_once_its_host_has_said_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    // The profile asks for a session; whether the host keeps one is not
    // known while the pane connects, and nothing is claimed.
    assert!(!label_of(&mut setup, 3).contains("no session"));

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    assert!(label_of(&mut setup, 3).contains("no session"));
}

#[gpui::test]
fn a_pane_that_is_kept_in_a_session_does_not_say_that_it_has_none(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    assert!(!label_of(&mut setup, 3).contains("no session"));
}

#[gpui::test]
fn a_pane_without_a_session_that_has_ended_says_how_it_ended_instead(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_without_a_session(&mut setup);

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    let label = label_of(&mut setup, 3);
    assert!(label.contains("255"), "{label}");
    assert!(!label.contains("no session"), "{label}");
}

#[gpui::test]
fn splitting_a_pane_on_a_host_opens_another_pane_on_that_host_beside_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    setup.core.take();
    let before = setup.shape();

    // Whoever splits a pane wants more room for the same work, on the same
    // machine.
    setup.cx.dispatch_action(SplitRight);

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
        }]
    );
    setup.announce(4);
    // It stands at the right of the pane that was split, and the sidebar
    // has it under the same host.
    // (A row takes the new pane into itself, right behind the one that was
    // split.)
    assert_eq!(setup.shape(), before.replace('3', "3 4"));
    let hosts: Vec<(String, usize)> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|group| {
                let panes = group.directories.iter().map(|d| d.rows.len()).sum();
                (group.host.clone(), panes)
            })
            .collect()
    });
    assert!(
        hosts
            .iter()
            .any(|(host, panes)| host.contains("Build box") && *panes == 2),
        "{hosts:?}"
    );
    // Its profile asks for a session: nothing is claimed while it connects,
    // and the next split from it goes to the host as well.
    assert!(!label_of(&mut setup, 4).contains("no session"));
    setup.cx.dispatch_action(SplitDown);
    assert!(matches!(
        setup.core.take().as_slice(),
        [Request::OpenSshPane { session: None, .. }]
    ));
}

#[gpui::test]
fn splitting_a_pane_without_a_session_gives_a_pane_that_says_so_too(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_without_a_session(&mut setup);

    setup.cx.dispatch_action(SplitRight);
    setup.announce(4);

    assert!(label_of(&mut setup, 4).contains("no session"));
}

#[gpui::test]
fn splitting_a_pane_of_this_machine_stays_on_this_machine(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    // The keyboard goes back to a local pane.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    setup.core.take();

    setup.cx.dispatch_action(SplitRight);

    let asked = setup.core.take();
    assert!(
        matches!(asked.as_slice(), [Request::OpenPane { .. }]),
        "{asked:?}"
    );
}

#[gpui::test]
fn asking_for_the_profiles_of_the_old_mimir_takes_them_over_and_says_how_many(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();

    press(&mut setup, "ssh-import");

    assert!(setup.core.take().contains(&Request::ImportGoProfiles {}));
    // The list has the profile now, and the user reads what was done: one
    // taken over, one that was here already, two that are no profiles.
    let (_, rows) = ssh_rows(&mut setup);
    assert!(rows.iter().any(|row| row.contains("Build box")), "{rows:?}");
    let notice = notice_of(&mut setup).expect("the user is told");
    for number in ["1", "2"] {
        assert!(notice.contains(number), "{notice}");
    }
}

#[gpui::test]
fn an_import_that_found_no_file_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Err(
        "no file with profiles of the earlier Mimir could be read".to_owned(),
    ));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("no file"), "{notice}");
    let (_, rows) = ssh_rows(&mut setup);
    assert!(rows.is_empty(), "{rows:?}");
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

/// "Kein Terminal-Inhalt in einer Datei oder Meldung" (`docs/SPEC.md`,
/// "Offenlegung"): what a pane shows reaches a client through `read_pane`
/// and through no other answer of the window, a refusal included.
#[gpui::test]
fn no_answer_to_a_client_but_read_pane_carries_what_a_pane_shows(cx: &mut TestAppContext) {
    const SHOWN: &str = "MIMIR-SHOWN-6c0f1e2d";
    let mut setup = open_two(cx);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: format!("{SHOWN}\r\n").into_bytes(),
    });
    assert_eq!(setup.row(1, 0), SHOWN);
    // What the core reads of the pane for `read_pane`.
    *setup.core.content.borrow_mut() = SHOWN.to_owned();

    let read = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Screen,
            lines: None,
            since: None,
        },
    );
    assert!(carried_text(&read).contains(SHOWN), "{read:?}");

    let listed = serde_json::to_string(&panes_for_the_gate(&mut setup)).unwrap();
    assert!(!listed.contains(SHOWN), "{listed}");
    for tool in [
        Tool::ReadAgent { pane: 1 },
        Tool::ReadInbox {},
        Tool::ListFolders {},
        Tool::ListProfiles {},
        Tool::ReadRecord {
            pane: 1,
            limit: None,
        },
        Tool::FocusPane { pane: 1 },
    ] {
        let name = format!("{tool:?}");
        let answer = carry(&mut setup, tool);
        let text = carried_text(&answer);
        assert!(!text.contains(SHOWN), "{name}: {text}");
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

#[gpui::test]
fn the_gate_is_told_every_pane_and_what_a_client_may_know_of_it(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    setup.cx.dispatch_action(MinimizePane);

    let panes = panes_for_the_gate(&mut setup);

    let host = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0]
            .host
            .clone()
    });
    assert_eq!(panes.len(), 3);
    assert_eq!(
        panes[0],
        PaneInfo {
            pane: 1,
            title: "vim notes.txt".into(),
            host: host.clone(),
            active: false,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        }
    );
    assert!(panes[1].active, "pane 2 got the keyboard when 3 went");
    assert!(panes[2].minimized && !panes[2].active);
    assert_eq!(panes[2].pane, 3);
}

#[gpui::test]
fn a_pane_is_isolated_in_the_window_and_the_window_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = Rc::new(RefCell::new(Vec::new()));
    setup.cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });

    setup.cx.dispatch_action(ToggleIsolation);

    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::Isolated {
            pane: PaneId(2),
            isolated: true
        }]
    );
    // Header and sidebar say it; the other pane is as it was.
    // Isolation is a tag of the row that never gives way (no longer a part
    // of the label).
    let tags_2 = sidebar_tags_of(&mut setup, 2);
    let tags_1 = sidebar_tags_of(&mut setup, 1);
    assert!(tags_2.iter().any(|tag| tag == "isolated"), "{tags_2:?}");
    assert!(!tags_1.iter().any(|tag| tag == "isolated"), "{tags_1:?}");
    // The gate is still told that the pane exists: it has to count it.
    assert_eq!(panes_for_the_gate(&mut setup).len(), 2);

    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(
        events.borrow().last(),
        Some(&WorkspaceEvent::Isolated {
            pane: PaneId(2),
            isolated: false
        })
    );
    // None of this is anything for a program.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_isolation_of_a_pane_is_there_again_after_a_restart(cx: &mut TestAppContext) {
    // The first run: pane 2 is isolated, and the layout says so by the
    // name of its session.
    let saved = {
        let mut setup = open_with_sessions(cx, &[], false);
        setup.announce(1);
        setup.split_right(2);
        setup.cx.dispatch_action(ToggleIsolation);
        layout_of(&mut setup)
    };
    assert_eq!(saved.isolated, ["pane-2"]);
}

#[gpui::test]
fn a_restored_pane_is_isolated_before_anybody_can_ask_for_it(cx: &mut TestAppContext) {
    let layout = mimir_ui::layout::Layout {
        version: mimir_ui::layout::VERSION,
        tree: None,
        minimized: Vec::new(),
        isolated: vec!["pane-2".to_owned()],
        sidebar_width: 186.,
        sidebar_shown: true,
        directories: Default::default(),
    };
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2"], layout);

    // The core has answered for both sessions; only the first pane has
    // been announced. The second is isolated already.
    setup.announce(1);
    assert_eq!(isolated(&mut setup), [2]);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
    // And a client that got past the gate by a mistake there is refused
    // here once more, as if the pane did not exist.
    let answer = carry(&mut setup, Tool::FocusPane { pane: 2 });
    assert!(refused_as_unknown(&answer), "{answer:?}");
}

#[gpui::test]
fn the_window_arranges_panes_for_a_client(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);

    assert_eq!(
        carry(&mut setup, Tool::FocusPane { pane: 1 }),
        Ok(Carried::Changed(Change::Focused { pane: 1 }))
    );
    assert_eq!(setup.active(), Some(PaneId(1)));

    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 2 }),
        Ok(Carried::Changed(Change::Minimized { pane: 2 }))
    );
    assert_eq!(setup.shape(), "[1 3]");
    // Doing it twice is no failure: the pane is as asked, and the window
    // says that nothing changed.
    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 2 }),
        Ok(Carried::Changed(Change::Nothing {}))
    );

    // Giving the keyboard to a minimised pane brings it back.
    assert_eq!(
        carry(&mut setup, Tool::FocusPane { pane: 2 }),
        Ok(Carried::Changed(Change::Focused { pane: 2 }))
    );
    assert_eq!(setup.shape(), "[1 2 3]");
    assert_eq!(setup.active(), Some(PaneId(2)));

    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 3 }),
        Ok(Carried::Changed(Change::Minimized { pane: 3 }))
    );
    assert_eq!(
        carry(&mut setup, Tool::RestorePane { pane: 3 }),
        Ok(Carried::Changed(Change::Restored { pane: 3 }))
    );
    assert_eq!(setup.shape(), "[1 2 3]");

    assert_eq!(
        carry(&mut setup, Tool::ZoomPane { pane: 1 }),
        Ok(Carried::Changed(Change::Zoomed { pane: 1, on: true }))
    );
    let zoomed = panes_for_the_gate(&mut setup);
    assert!(zoomed[0].zoomed && !zoomed[1].zoomed);
    assert_eq!(
        carry(&mut setup, Tool::ZoomPane { pane: 1 }),
        Ok(Carried::Changed(Change::Zoomed { pane: 1, on: false }))
    );
    assert!(!panes_for_the_gate(&mut setup)[0].zoomed);
    // Nothing of this reached a program.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_pane_opened_for_a_client_is_reported_with_its_number(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenPane {
        beside: Some(1),
        side: Some(Side::Below),
        name: None,
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    setup.announce(3);

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    assert_eq!(setup.shape(), "[{1 3} 2]");
    let asked = setup.core.take();
    assert!(
        matches!(asked.as_slice(), [Request::OpenPane { .. }]),
        "{asked:?}"
    );
}

fn name_of(setup: &mut Setup, pane: u64) -> Option<String> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_name(PaneId(pane)).map(str::to_owned)
    })
}

#[gpui::test]
fn a_pane_opened_for_a_client_with_a_name_carries_it_before_the_client_hears_of_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenPane {
        beside: Some(1),
        side: None,
        name: Some("logs".to_owned()),
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    setup.announce(3);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    assert_eq!(name_of(&mut setup, 3).as_deref(), Some("logs"));
    let told = panes_for_the_gate(&mut setup);
    let new = told.iter().find(|info| info.pane == 3).expect("listed");
    assert_eq!(new.name.as_deref(), Some("logs"));
    // The panes there were keep what they had.
    assert_eq!(name_of(&mut setup, 1), None);
}

#[gpui::test]
fn a_name_the_gate_did_not_clean_is_not_given_to_a_new_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenPane {
        beside: Some(1),
        side: None,
        name: Some("a\u{202e}b".to_owned()),
    };
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    setup.announce(3);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    assert_eq!(name_of(&mut setup, 3), None);
}

#[gpui::test]
fn a_pane_is_named_for_a_client_and_an_empty_name_takes_it_away(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    assert_eq!(
        carry(
            &mut setup,
            Tool::NamePane {
                pane: 1,
                name: "build".into()
            }
        ),
        Ok(Carried::Changed(Change::Named { pane: 1 }))
    );
    assert_eq!(name_of(&mut setup, 1).as_deref(), Some("build"));
    let heading = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_heading(PaneId(1)));
    assert!(heading.expect("a heading").contains("build"));
    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    assert!(notice.expect("the user sees it").contains('1'));

    assert_eq!(
        carry(
            &mut setup,
            Tool::NamePane {
                pane: 1,
                name: String::new()
            }
        ),
        Ok(Carried::Changed(Change::Unnamed { pane: 1 }))
    );
    assert_eq!(name_of(&mut setup, 1), None);

    // A name the gate would not have let through is refused here too.
    let wrong = carry(
        &mut setup,
        Tool::NamePane {
            pane: 1,
            name: "a\u{200b}b".into(),
        },
    );
    assert!(
        matches!(&wrong, Err(refusal) if refusal.code == RefusalCode::Invalid),
        "{wrong:?}"
    );
    assert_eq!(name_of(&mut setup, 1), None);
    assert_eq!(setup.core.take(), [], "nothing reached a program");
}

#[gpui::test]
fn a_pane_that_cannot_be_opened_for_a_client_is_an_answer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.opening_fails.set(true);

    let answer = carry(
        &mut setup,
        Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        },
    );

    assert!(
        matches!(&answer, Err(refusal) if refusal.code == RefusalCode::Busy),
        "{answer:?}"
    );
}

#[gpui::test]
fn what_a_pane_shows_is_read_from_the_core_for_a_client(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.content.borrow_mut() = "$ ls\nCargo.toml".to_owned();

    let screen = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Screen,
            lines: None,
            since: None,
        },
    );
    let all = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Scrollback,
            lines: None,
            since: None,
        },
    );

    let content = Ok(Carried::Content {
        pane: 1,
        text: "$ ls\nCargo.toml".to_owned(),
        complete: true,
        marker: None,
    });
    assert_eq!(screen, content);
    assert_eq!(all, content);
    assert_eq!(
        setup.core.take(),
        [
            Request::ReadPane {
                pane: PaneId(1),
                scope: ReadScope::Screen,
                lines: None,
                since: None,
            },
            Request::ReadPane {
                pane: PaneId(1),
                scope: ReadScope::All,
                lines: None,
                since: None,
            },
        ]
    );
    // A pane in which no command has finished has no last output to give.
    let last = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::LastOutput,
            lines: None,
            since: None,
        },
    );
    assert!(
        matches!(&last, Err(refusal) if refusal.code == RefusalCode::Busy),
        "{last:?}"
    );
}

#[gpui::test]
fn a_read_in_pieces_reaches_the_core_with_its_bounds(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.content.borrow_mut() = "Cargo.toml".to_owned();

    let piece = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Scrollback,
            lines: Some(40),
            since: Some(12),
        },
    );

    assert_eq!(
        piece,
        Ok(Carried::Content {
            pane: 1,
            text: "Cargo.toml".to_owned(),
            complete: true,
            marker: None,
        })
    );
    assert_eq!(
        setup.core.take(),
        [Request::ReadPane {
            pane: PaneId(1),
            scope: ReadScope::All,
            lines: Some(40),
            since: Some(12),
        }]
    );
}

#[gpui::test]
fn text_of_a_client_goes_in_without_enter_and_enter_is_its_own_step(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    let written = carry(
        &mut setup,
        Tool::WriteText {
            pane: 1,
            text: "cargo test".into(),
        },
    );
    assert_eq!(
        written,
        Ok(Carried::Changed(Change::TextWritten { pane: 1, bytes: 10 }))
    );
    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "cargo test".into(),
            confirmed: true,
        }]
    );
    // The window says that a client wrote, and where: never what.
    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let notice = notice.expect("the user sees it");
    assert!(
        notice.contains('1') && !notice.contains("cargo test"),
        "{notice}"
    );

    assert_eq!(
        carry(&mut setup, Tool::SendEnter { pane: 1 }),
        Ok(Carried::Changed(Change::Entered { pane: 1 }))
    );
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"\r".to_vec(),
        }]
    );

    // Text with keys in it (the gate has asked the user for it) is sent as
    // the keys it is.
    let keys = carry(
        &mut setup,
        Tool::WriteText {
            pane: 2,
            text: "q\u{3}".into(),
        },
    );
    assert_eq!(
        keys,
        Ok(Carried::Changed(Change::TextWritten { pane: 2, bytes: 2 }))
    );
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"q\x03".to_vec(),
        }]
    );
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

#[gpui::test]
fn a_key_of_a_client_sends_what_the_same_key_typed_sends(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let pane = setup.active().expect("a pane has the keyboard");

    for (key, typed) in [
        (NamedKey::Up, "up"),
        (NamedKey::Down, "down"),
        (NamedKey::Left, "left"),
        (NamedKey::Right, "right"),
        (NamedKey::Home, "home"),
        (NamedKey::End, "end"),
        (NamedKey::PageUp, "pageup"),
        (NamedKey::PageDown, "pagedown"),
        (NamedKey::Tab, "tab"),
        (NamedKey::ShiftTab, "shift-tab"),
        (NamedKey::Backspace, "backspace"),
        (NamedKey::Delete, "delete"),
        (NamedKey::Escape, "escape"),
        (NamedKey::CtrlC, "ctrl-c"),
        (NamedKey::CtrlD, "ctrl-d"),
    ] {
        let sent = bytes_of_key(&mut setup, pane, key);
        let typed = bytes_of_typed(&mut setup, pane, typed);
        assert_eq!(sent, typed, "{key:?}");
    }

    // The bytes themselves, for the keys the dialogs of a program need.
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1b[B");
    assert_eq!(
        bytes_of_key(&mut setup, pane, NamedKey::ShiftTab),
        b"\x1b[Z"
    );
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::CtrlC), b"\x03");
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Backspace), b"\x7f");
}

#[gpui::test]
fn a_key_of_a_client_follows_the_mode_the_terminal_is_in(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let pane = setup.active().expect("a pane has the keyboard");

    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1b[B");

    // The program asks for the other form of the cursor keys.
    setup.event(Event::Output {
        pane,
        bytes: b"\x1b[?1h".to_vec(),
    });
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1bOB");
    let typed = bytes_of_typed(&mut setup, pane, "down");
    assert_eq!(typed, b"\x1bOB");
    // Keys that the mode does not change stay as they are.
    assert_eq!(
        bytes_of_key(&mut setup, pane, NamedKey::ShiftTab),
        b"\x1b[Z"
    );
    assert_eq!(
        bytes_of_key(&mut setup, pane, NamedKey::PageDown),
        b"\x1b[6~"
    );

    // And back.
    setup.event(Event::Output {
        pane,
        bytes: b"\x1b[?1l".to_vec(),
    });
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1b[B");
}

#[gpui::test]
fn the_window_says_that_a_client_sent_a_key_and_which(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    carry(
        &mut setup,
        Tool::SendKey {
            pane: 1,
            key: NamedKey::PageUp,
        },
    )
    .expect("carried out");

    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let notice = notice.expect("the user sees it");
    assert!(
        notice.contains('1') && notice.contains("page_up"),
        "{notice}"
    );
}

#[gpui::test]
fn a_pane_is_closed_for_a_client_by_the_core(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    assert_eq!(
        carry(&mut setup, Tool::ClosePane { pane: 1 }),
        Ok(Carried::Changed(Change::Closed { pane: 1 }))
    );

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(1) }]);
}

#[gpui::test]
fn a_pane_that_is_isolated_or_not_there_is_refused_alike_and_nothing_happens(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.core.take();
    let tools = |pane: u64| {
        vec![
            Tool::ReadPane {
                pane,
                what: ReadWhat::Screen,
                lines: None,
                since: None,
            },
            Tool::ReadAgent { pane },
            Tool::FocusPane { pane },
            Tool::MinimizePane { pane },
            Tool::RestorePane { pane },
            Tool::ZoomPane { pane },
            Tool::WriteText {
                pane,
                text: "x".into(),
            },
            Tool::SendEnter { pane },
            Tool::SendKey {
                pane,
                key: NamedKey::Down,
            },
            Tool::SendKey {
                pane,
                key: NamedKey::CtrlC,
            },
            Tool::ClosePane { pane },
            Tool::OpenPane {
                beside: Some(pane),
                side: None,
                name: None,
            },
            Tool::NamePane {
                pane,
                name: "build".into(),
            },
        ]
    };

    // Pane 2 is isolated, pane 9 does not exist.
    for (isolated_tool, missing_tool) in tools(2).into_iter().zip(tools(9)) {
        let isolated = carry(&mut setup, isolated_tool.clone());
        let missing = carry(&mut setup, missing_tool);
        assert!(
            refused_as_unknown(&isolated),
            "{isolated_tool:?}: {isolated:?}"
        );
        assert_eq!(isolated, missing, "{isolated_tool:?}");
    }
    assert_eq!(setup.core.take(), [], "nothing reached a program");
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.active(), Some(PaneId(2)));

    // The list of panes is the gate's to answer, not the window's to act on.
    let list = carry(&mut setup, Tool::ListPanes {});
    assert!(
        matches!(&list, Err(refusal) if refusal.code == RefusalCode::Invalid),
        "{list:?}"
    );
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

/// What the window asks right now, in words.
fn question(setup: &mut Setup) -> Option<String> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.question())
}

fn answered(verdict: &mut Verdict) -> Option<bool> {
    verdict.try_recv().ok()
}

#[gpui::test]
fn a_call_of_the_highest_level_is_asked_in_the_window_and_waits_for_the_user(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);

    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });

    // The question says who wants what where, and nothing is decided yet.
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("claude-code"), "{asked}");
    assert!(asked.contains("Enter"), "{asked}");
    assert!(asked.contains('1'), "{asked}");
    assert!(setup.cx.debug_bounds("ai-question").is_some());
    assert_eq!(answered(&mut verdict), None);
    assert_eq!(setup.core.take(), [], "nothing was sent to a program");

    press(&mut setup, "ai-question-allow");

    assert_eq!(answered(&mut verdict), Some(true));
    assert_eq!(question(&mut setup), None);
    assert!(setup.cx.debug_bounds("ai-question").is_none());
    // The window only answers; carrying out is the gate's next step.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_question_for_a_key_names_the_key_and_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    let verdict = ask_the_user(
        &mut setup,
        1,
        Tool::SendKey {
            pane: 1,
            key: NamedKey::CtrlD,
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("claude-code"), "{asked}");
    assert!(asked.contains("ctrl_d"), "{asked}");
    assert!(asked.contains('1'), "{asked}");
    assert!(!asked.contains("send_key"), "{asked}");
    drop(verdict);
    assert_eq!(setup.core.take(), [], "nothing was sent to a program");
}

#[gpui::test]
fn the_question_for_a_name_shows_the_pane_the_old_and_the_new_name_and_two_answers(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{offer_for, Check, Verdict as Answer};
    let mut setup = open_two(cx);
    assert_eq!(
        carry(
            &mut setup,
            Tool::NamePane {
                pane: 2,
                name: "db-test".into()
            }
        ),
        Ok(Carried::Changed(Change::Named { pane: 2 }))
    );
    let tool = Tool::NamePane {
        pane: 2,
        name: "db-prod".into(),
    };
    let offer = offer_for(&tool);
    let mut verdict = ask_with_check(&mut setup, 1, tool, Check::default(), offer);

    let asked = question(&mut setup).expect("the window asks");
    for part in ["claude-code", "2", "db-test", "db-prod"] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    // Once and no, nothing for the pane and nothing for good.
    assert!(setup.cx.debug_bounds("ai-question-allow").is_some());
    assert!(setup.cx.debug_bounds("ai-question-refuse").is_some());
    assert!(setup.cx.debug_bounds("ai-question-pane").is_none());
    assert!(setup.cx.debug_bounds("ai-question-always").is_none());
    press(&mut setup, "ai-question-allow");
    assert_eq!(verdict.try_recv().ok(), Some(Answer::Once));

    // Taking a name away says so.
    let tool = Tool::NamePane {
        pane: 1,
        name: String::new(),
    };
    let offer = offer_for(&tool);
    let _verdict = ask_with_check(&mut setup, 2, tool, Check::default(), offer);
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("take the name away"), "{asked}");
    assert_eq!(setup.core.take(), [], "the window only answers");
}

#[gpui::test]
fn the_user_refuses_with_a_click_or_with_the_key_for_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    let mut by_click = ask_the_user(&mut setup, 1, Tool::ClosePane { pane: 2 });
    press(&mut setup, "ai-question-refuse");
    assert_eq!(answered(&mut by_click), Some(false));
    assert_eq!(question(&mut setup), None);

    let mut by_key = ask_the_user(&mut setup, 2, Tool::ClosePane { pane: 2 });
    setup.cx.simulate_keystrokes("ctrl-shift-n");
    assert_eq!(answered(&mut by_key), Some(false));

    let mut allowed = ask_the_user(&mut setup, 3, Tool::ClosePane { pane: 2 });
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    assert_eq!(answered(&mut allowed), Some(true));
    assert_eq!(
        setup.core.take(),
        [],
        "the keys were not input for a program"
    );
}

#[gpui::test]
fn what_the_user_types_while_a_question_stands_is_no_answer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });

    // Enter, y and Escape go to the program the user is working in. A
    // question that took the keyboard would turn a keystroke meant for
    // the shell into a yes.
    setup.cx.simulate_keystrokes("enter");
    setup.cx.simulate_input("y");
    setup.cx.simulate_keystrokes("escape");

    assert_eq!(answered(&mut verdict), None);
    assert!(question(&mut setup).is_some());
    let typed = setup.core.take();
    assert!(
        matches!(
            typed.first(),
            Some(Request::Input { pane: PaneId(2), bytes }) if bytes == b"\r"
        ),
        "{typed:?}"
    );
}

#[gpui::test]
fn keys_a_client_wants_to_send_are_shown_as_what_they_are(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let tool = Tool::WriteText {
        pane: 1,
        text: "rm -rf build\n\u{3}\u{1b}[A".into(),
    };

    let _verdict = ask_the_user(&mut setup, 1, tool);

    let asked = question(&mut setup).expect("the window asks");
    // The words are there to be read, and every key in them is named: no
    // line break and no escape sequence reaches the screen as itself.
    assert!(asked.contains("rm -rf build"), "{asked:?}");
    assert!(asked.contains("⏎"), "{asked:?}");
    assert!(asked.contains("^C"), "{asked:?}");
    assert!(asked.contains("^["), "{asked:?}");
    assert!(!asked.chars().any(char::is_control), "{asked:?}");
}

#[gpui::test]
fn a_long_text_is_cut_and_the_question_says_how_much_there_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let tool = Tool::WriteText {
        pane: 1,
        text: format!("{}\n", "x".repeat(5000)),
    };

    let _verdict = ask_the_user(&mut setup, 1, tool);

    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.chars().count() < 800, "{}", asked.chars().count());
    assert!(
        asked.contains("5001"),
        "it says how many characters: {asked}"
    );
}

#[gpui::test]
fn a_question_the_gate_took_back_leaves_the_window(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut verdict = ask_the_user(&mut setup, 7, Tool::SendEnter { pane: 1 });

    // The client is gone or the time is up: the gate withdraws.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Withdraw { id: 7 }, window, cx)
        });
    setup.cx.run_until_parked();

    assert_eq!(question(&mut setup), None);
    // Nobody said yes: the one who asked hears that the question is gone.
    assert!(matches!(
        verdict.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
    // Taking back a question that is not there changes nothing.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Withdraw { id: 99 }, window, cx)
        });
}

#[gpui::test]
fn questions_wait_in_line_and_each_gets_its_own_answer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut first = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let mut second = ask_the_user(&mut setup, 2, Tool::ClosePane { pane: 2 });

    // One question at a time; the count says that more wait.
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("Enter"), "{asked}");
    press(&mut setup, "ai-question-refuse");

    assert_eq!(answered(&mut first), Some(false));
    assert_eq!(answered(&mut second), None);
    let asked = question(&mut setup).expect("the second question");
    assert!(!asked.contains("Enter"), "{asked}");
    press(&mut setup, "ai-question-allow");
    assert_eq!(answered(&mut second), Some(true));
    assert_eq!(question(&mut setup), None);
}

#[gpui::test]
fn a_question_about_a_pane_that_is_isolated_or_gone_is_answered_with_no(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);

    let mut isolated = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 2 });
    let mut missing = ask_the_user(&mut setup, 2, Tool::SendEnter { pane: 9 });

    // The user is not asked about a pane no client may reach.
    assert_eq!(answered(&mut isolated), Some(false));
    assert_eq!(answered(&mut missing), Some(false));
    assert_eq!(question(&mut setup), None);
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

#[gpui::test]
fn what_went_well_is_said_without_the_colour_of_a_failure(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    // The user is told, and not in the colour that means something failed.
    assert!(notice_of(&mut setup).is_some());
    assert!(!says_a_failure(&mut setup));
    let failed: Hsla = gpui::rgb(mimir_ui::theme::FAILED_SURFACE).into();
    assert_ne!(notice_background(&mut setup), failed);
}

#[gpui::test]
fn what_went_wrong_keeps_the_colour_of_a_failure(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Err("no file".to_owned()));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    assert!(says_a_failure(&mut setup));
    let failed: Hsla = gpui::rgb(mimir_ui::theme::FAILED_SURFACE).into();
    assert_eq!(notice_background(&mut setup), failed);
}

#[gpui::test]
fn a_failure_is_not_covered_by_something_that_went_well_after_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    // First the import fails, then one works.
    *setup.core.old_profiles.borrow_mut() = Some(Err("no file".to_owned()));
    press(&mut setup, "ssh-import");
    let failure = notice_of(&mut setup).expect("the failure is said");
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    press(&mut setup, "ssh-import");

    // The failure stays until the user has taken it away; then what went
    // well is read.
    assert_eq!(notice_of(&mut setup).as_deref(), Some(failure.as_str()));
    assert!(says_a_failure(&mut setup));
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    setup.cx.run_until_parked();
    assert!(!says_a_failure(&mut setup));
    assert!(notice_of(&mut setup).is_some());
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    setup.cx.run_until_parked();
    assert_eq!(notice_of(&mut setup), None);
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

#[gpui::test]
fn files_dropped_on_a_pane_on_a_host_are_put_on_that_host(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));

    drop_files(
        &mut setup,
        3,
        &["/home/dev/shot one.png", "/home/dev/notes.txt"],
    );

    // One after the other, each as it is: the core gives the names on the
    // host and types the paths into the pane.
    assert_eq!(
        setup.core.take(),
        [
            file(3, "/home/dev/shot one.png"),
            file(3, "/home/dev/notes.txt")
        ]
    );
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn files_dropped_on_a_pane_of_this_machine_only_get_their_paths_typed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    drop_files(
        &mut setup,
        1,
        &[
            "/home/dev/shot one.png",
            "/home/dev/it's.txt",
            "/srv/a-b_c.d",
        ],
    );

    // Each path is one word for a shell; nothing is copied anywhere.
    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: r"'/home/dev/shot one.png' '/home/dev/it'\''s.txt' /srv/a-b_c.d".to_owned(),
            confirmed: true,
        }]
    );
}

#[gpui::test]
fn a_picture_in_the_clipboard_is_pasted_into_a_pane_on_a_host_as_a_file_there(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    put_picture_into_the_clipboard(&mut setup, gpui::ImageFormat::Png);

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [Request::UploadToPane {
            pane: PaneId(3),
            source: UploadSource::Image {
                bytes: picture(),
                extension: "png".to_owned(),
            },
        }]
    );
}

#[gpui::test]
fn text_in_the_clipboard_is_pasted_as_text_on_a_host_as_everywhere(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("ls -la".to_owned()));

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(3),
            text: "ls -la".to_owned(),
            confirmed: false,
        }]
    );
}

#[gpui::test]
fn a_picture_for_a_pane_of_this_machine_goes_nowhere_and_the_window_says_why(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    put_picture_into_the_clipboard(&mut setup, gpui::ImageFormat::Png);

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert!(notice_of(&mut setup).is_some());
}

#[gpui::test]
fn a_kind_of_picture_that_is_not_put_on_hosts_is_said_and_not_sent(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    put_picture_into_the_clipboard(&mut setup, gpui::ImageFormat::Svg);

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert!(notice_of(&mut setup).is_some());
}

#[gpui::test]
fn an_upload_that_fails_is_said_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    *setup.core.upload_fails.borrow_mut() = Some("the host is not connected".to_owned());

    drop_files(&mut setup, 3, &["/home/dev/shot.png"]);

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("the host is not connected"), "{notice}");
    // The pane no longer says that something is on its way.
    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    assert!(!label.contains("uploading"), "{label}");
}

#[gpui::test]
fn while_a_file_is_on_its_way_the_pane_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.core.upload_hangs.set(true);

    drop_files(&mut setup, 3, &["/home/dev/large.bin"]);

    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    assert!(label.contains("uploading"), "{label}");
    // The other panes say nothing of the kind.
    assert!(!rows[0].1.contains("uploading"));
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

#[gpui::test]
fn the_log_names_a_profile_by_what_the_user_calls_it(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::{LogOutcome, LogRow};
    let mut setup = with_two_profiles(cx);
    let row = |profile: &str| LogRow {
        time: 1_766_160_000_000,
        role: "mcp".into(),
        client: "claude-code".into(),
        tool: "connect_profile".into(),
        level: Some(4),
        pane: None,
        profile: Some(profile.to_owned()),
        key: None,
        size: None,
        outcome: LogOutcome::Done,
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
    };
    // The log holds ids: one of a profile that is there, one of a profile
    // that was deleted since.
    let state = mimir_ui::audit_page::AuditState {
        entries: vec![
            row(&build_box().id),
            row("000000000000000000000000000000ff"),
        ],
        ..Default::default()
    };

    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_audit_state(state, 1_766_160_005_000, cx)
    });
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);

    let shown: Vec<Option<String>> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.audit_page().expect("the page is open").read(cx);
        page.lines().into_iter().map(|line| line.pane).collect()
    });
    // The newest first. A profile that is gone keeps its id: the log
    // does not pretend to know more than it holds.
    assert_eq!(
        shown,
        [
            Some("profile 000000000000000000000000000000ff".to_owned()),
            Some("profile Build box".to_owned()),
        ]
    );
}

#[gpui::test]
fn the_log_row_of_the_sidebar_shows_the_log_and_asks_for_it_to_be_read(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    assert!(!audit_shown(&mut setup));

    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);

    assert!(audit_shown(&mut setup));
    assert!(setup.cx.debug_bounds("audit-page").is_some());
    // The log is on the disk and not the window's to read: its owner is
    // asked, every time the page is opened.
    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);
    // The panes are behind the page, and nothing was said to a program.
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_log_page_shows_what_its_owner_read(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);

    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_audit_state(one_entry(), 1_766_160_060_000, cx)
    });

    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .audit_page()
            .map(|page| page.read(cx).state().clone())
    });
    assert_eq!(shown, Some(one_entry()));
    assert!(setup.cx.debug_bounds("audit-row-0").is_some());
}

#[gpui::test]
fn reading_the_log_again_is_asked_of_its_owner(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_audit_state(one_entry(), 1_766_160_060_000, cx)
    });
    let events = told(&mut setup);

    press(&mut setup, "audit-again");

    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);
}

#[gpui::test]
fn the_key_for_the_log_opens_it_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-l");
    assert!(audit_shown(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    assert!(!audit_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(
        setup.core.take(),
        [],
        "the keys were not input for a program"
    );
}

#[gpui::test]
fn the_page_about_ai_leads_to_the_log_the_way_the_key_for_the_log_does(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::PageKind;
    let mut setup = open_two(cx);
    let open_page = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).open_page()
        })
    };
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    // The page is long; the window is made tall enough to show its end.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(6000.)));
    setup.cx.run_until_parked();
    assert_eq!(open_page(&mut setup), Some(PageKind::Ai));
    setup.core.take();
    let events = told(&mut setup);

    press(&mut setup, "ai-open-log");

    // The log stands where the page about AI stood, and the sidebar marks
    // it as the open page.
    assert!(audit_shown(&mut setup) && !ai_shown(&mut setup));
    assert!(setup.cx.debug_bounds("audit-page").is_some());
    assert!(setup.cx.debug_bounds("ai-page").is_none());
    assert_eq!(open_page(&mut setup), Some(PageKind::Audit));
    // Its owner is asked to read the log, as every time that page is
    // opened. Which page is shown the window decided itself: nobody is
    // told of that wish, and nothing of it is for a program.
    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);
    assert_eq!(setup.core.take(), []);

    // The key for the log does the same from the same place: afterwards
    // the two ways cannot be told apart.
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    assert_eq!(open_page(&mut setup), Some(PageKind::Ai));
    events.borrow_mut().clear();
    setup.cx.simulate_keystrokes("ctrl-shift-l");
    setup.cx.run_until_parked();
    assert!(audit_shown(&mut setup) && !ai_shown(&mut setup));
    assert_eq!(open_page(&mut setup), Some(PageKind::Audit));
    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);

    // And the log is left for the panes as it is when its key opened it
    // from there.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(!audit_shown(&mut setup) && !ai_shown(&mut setup));
    assert_eq!(open_page(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn of_all_pages_one_stands_in_the_place_of_the_panes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let shown = |setup: &mut Setup| {
        (
            settings_shown(setup),
            ai_shown(setup),
            ssh_shown(setup),
            audit_shown(setup),
        )
    };

    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    assert_eq!(shown(&mut setup), (false, false, false, true));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    assert_eq!(shown(&mut setup), (false, false, true, false));
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    assert_eq!(shown(&mut setup), (false, true, false, false));
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    assert_eq!(shown(&mut setup), (false, false, false, true));
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert_eq!(shown(&mut setup), (true, false, false, false));
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert_eq!(shown(&mut setup), (false, false, false, false));
    assert_eq!(setup.active(), Some(PaneId(1)));
}

// The tools for SSH, as the window carries them out for the gate.

#[gpui::test]
fn the_window_tells_the_gate_which_profiles_there_are_by_id_and_name(cx: &mut TestAppContext) {
    use mimir_proto::control::ProfileInfo;
    let mut setup = with_two_profiles(cx);

    let carried = carry(&mut setup, Tool::ListProfiles {});

    assert_eq!(
        carried,
        Ok(Carried::Profiles(vec![
            ProfileInfo {
                profile: build_box().id,
                name: "Build box".to_owned(),
                purpose: None,
            },
            ProfileInfo {
                profile: staging().id,
                name: "deploy@staging.example.org".to_owned(),
                purpose: None,
            },
        ]))
    );
    // A look: nothing is asked of the core for it.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_client_that_connects_gets_the_pane_and_the_user_sees_that_it_did(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::ConnectProfile {
        profile: build_box().id,
        name: None,
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();

    // The pane is asked for as if the user had chosen the profile ...
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: true,
        }]
    );
    setup.announce(3);
    // ... and the client is told its number.
    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    // The window says that a client did this, and where.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("Build box"), "{notice}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_client_cannot_connect_to_a_profile_that_is_not_there(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let carried = carry(
        &mut setup,
        Tool::ConnectProfile {
            profile: "000000000000000000000000000000ff".to_owned(),
            name: None,
        },
    );

    assert_eq!(
        carried.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_question_about_a_connection_names_the_profile(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let _verdict = ask_the_user(
        &mut setup,
        7,
        Tool::ConnectProfile {
            profile: build_box().id,
            name: None,
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    // By what the user calls it, and that it leads to another machine.
    assert!(asked.contains("Build box"), "{asked}");
    assert!(asked.contains("another machine"), "{asked}");
    assert!(!asked.contains(&build_box().id), "{asked}");
}

#[gpui::test]
fn a_pane_a_client_opens_on_a_host_with_a_name_carries_it_before_the_client_hears_of_it(
    cx: &mut TestAppContext,
) {
    let mut setup = with_two_profiles(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::ConnectProfile {
        profile: build_box().id,
        name: Some("prod-db".to_owned()),
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    // The pane is asked for as without a name: the name is the window's.
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: true,
        }]
    );
    setup.announce(3);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    assert_eq!(name_of(&mut setup, 3).as_deref(), Some("prod-db"));
    let told = panes_for_the_gate(&mut setup);
    let new = told.iter().find(|info| info.pane == 3).expect("listed");
    assert_eq!(new.name.as_deref(), Some("prod-db"));
    // The panes there were keep what they had.
    assert_eq!(name_of(&mut setup, 1), None);
}

#[gpui::test]
fn the_question_about_a_connection_shows_the_name_the_new_pane_will_get(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let _verdict = ask_the_user(
        &mut setup,
        7,
        Tool::ConnectProfile {
            profile: build_box().id,
            name: Some("prod-db".to_owned()),
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("Build box"), "{asked}");
    assert!(asked.contains("“prod-db”"), "{asked}");
    assert!(asked.contains("new pane"), "{asked}");

    // Without a name the question says nothing of one.
    setup.cx.dispatch_action(mimir_ui::workspace::RefuseAi);
    setup.cx.run_until_parked();
    let _verdict = ask_the_user(
        &mut setup,
        8,
        Tool::ConnectProfile {
            profile: build_box().id,
            name: None,
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(!asked.contains("new pane"), "{asked}");
}

// The tools for sessions on a host, as the window carries them out.

/// The build box with a pane in `SESSION_ON_HOST` and another session,
/// `WITHOUT_PANE`, that runs there without one.
fn with_a_session_without_a_pane<'a>(cx: &'a mut TestAppContext) -> Setup<'a> {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    setup
}

#[gpui::test]
fn a_client_is_told_the_sessions_without_a_pane_and_no_other(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );

    // The one a pane shows is that pane's: it is reached as a pane, if at
    // all, and not listed here.
    assert_eq!(
        carried,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );
    // A profile that is not there has no sessions to speak of.
    let nobody = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: "000000000000000000000000000000ff".to_owned(),
        },
    );
    assert_eq!(
        nobody.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
}

#[gpui::test]
fn a_client_opens_a_pane_for_a_session_without_one_and_the_user_sees_it(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenHostSession {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
        name: None,
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: true,
        }]
    );
    setup.announce(4);
    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains(WITHOUT_PANE), "{notice}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_a_client_opens_for_a_session_with_a_name_carries_it(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenHostSession {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
        name: Some("nightly".to_owned()),
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: true,
        }]
    );
    setup.announce(4);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    assert_eq!(name_of(&mut setup, 4).as_deref(), Some("nightly"));
}

#[gpui::test]
fn the_question_about_a_session_shows_the_name_the_new_pane_will_get(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let _open = ask_the_user(
        &mut setup,
        7,
        Tool::OpenHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
            name: Some("nightly".to_owned()),
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains(WITHOUT_PANE), "{asked}");
    assert!(asked.contains("“nightly”"), "{asked}");
    assert!(asked.contains("new pane"), "{asked}");
}

#[gpui::test]
fn a_client_ends_a_session_without_a_pane_and_the_user_sees_it(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let carried = carry(
        &mut setup,
        Tool::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );

    assert_eq!(carried, Ok(Carried::Changed(Change::SessionEnded {})));
    assert_eq!(
        setup.core.take(),
        [Request::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        }]
    );
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains(WITHOUT_PANE), "{notice}");
}

#[gpui::test]
fn a_client_cannot_reach_the_session_of_a_pane_through_the_tools_for_sessions(
    cx: &mut TestAppContext,
) {
    let mut setup = with_a_session_without_a_pane(cx);
    // The pane that shows the session is isolated: no client is to reach
    // it, and so not its session either. (The same holds for a pane that
    // is not isolated: it is reached as a pane, with the rules of panes.)
    setup.cx.dispatch_action(ToggleIsolation);
    setup.core.take();

    for end in [false, true] {
        let (profile, session) = (build_box().id, SESSION_ON_HOST.to_owned());
        let tool = if end {
            Tool::EndHostSession { profile, session }
        } else {
            Tool::OpenHostSession {
                profile,
                session,
                name: None,
            }
        };
        let carried = carry(&mut setup, tool);
        assert_eq!(
            carried.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid),
            "end: {end}"
        );
    }
    // Nothing was asked of the core: the session of the pane runs on.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_questions_about_a_session_name_the_session_and_the_profile(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let _open = ask_the_user(
        &mut setup,
        7,
        Tool::OpenHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
            name: None,
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(
        asked.contains("Build box") && asked.contains(WITHOUT_PANE),
        "{asked}"
    );

    let mut setup = setup;
    setup.cx.dispatch_action(mimir_ui::workspace::RefuseAi);
    setup.cx.run_until_parked();
    let _end = ask_the_user(
        &mut setup,
        8,
        Tool::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(
        asked.contains("Build box") && asked.contains(WITHOUT_PANE),
        "{asked}"
    );
    // Ending is said for what it is.
    assert!(asked.contains("ends"), "{asked}");
}

#[gpui::test]
fn the_sidebar_is_told_which_page_is_open_and_when_the_panes_are_back(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::PageKind;
    let mut setup = open_two(cx);
    let open_page = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).open_page()
        })
    };
    assert_eq!(open_page(&mut setup), None);

    // Each way to a page marks that page and no other.
    for (event, page) in [
        (SidebarEvent::OverviewRequested, PageKind::Overview),
        (SidebarEvent::SshRequested, PageKind::Ssh),
        (SidebarEvent::VaultRequested, PageKind::Vault),
        (SidebarEvent::AiRequested, PageKind::Ai),
        (SidebarEvent::HooksRequested, PageKind::Hooks),
        (SidebarEvent::AuditRequested, PageKind::Audit),
        (SidebarEvent::SettingsRequested, PageKind::Settings),
    ] {
        choose_in_sidebar(&mut setup, event);
        assert_eq!(open_page(&mut setup), Some(page), "{page:?}");
    }

    // Escape leaves the page: the panes are back, and nothing is marked.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert_eq!(open_page(&mut setup), None);

    // A pane that is chosen takes the place of a page as well.
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    assert_eq!(open_page(&mut setup), Some(PageKind::Audit));
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert_eq!(open_page(&mut setup), None);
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

#[gpui::test]
fn the_agent_panel_is_put_away_until_its_key_brings_it_out_at_the_right_of_the_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));

    // Put away, it is not there, and the core is asked nothing: Mimir does
    // not look at what agents say unless the user wants to see it.
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    a_while(&mut setup);
    a_while(&mut setup);
    assert!(agent_questions(&setup.core.take()).is_empty());

    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(panel_shown(&mut setup));
    let window = setup.cx.update(|window, _| window.viewport_size());
    let panel = setup
        .cx
        .debug_bounds("agent-panel")
        .expect("the panel is shown");
    let pane = setup.pane_bounds(1);
    // At the right edge, as wide as a window of this width gives it, and
    // the pane ends where it begins.
    assert!(near(panel.right(), window.width), "{panel:?}");
    assert!(near(
        panel.size.width,
        px(workspace::agent_width(f32::from(window.width)))
    ));
    assert!(near(pane.right(), panel.left()), "{pane:?} {panel:?}");
    assert!(near(panel.size.height, pane.size.height), "{panel:?}");
    // The keyboard stays in the pane: the panel is read while one types.
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));

    // The same key puts it away again.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    assert!(near(setup.pane_bounds(1).right(), window.width));
}

#[gpui::test]
fn the_panel_shows_the_agent_of_the_active_pane_and_is_sent_only_what_is_new(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();

    // Asked once, with nothing known.
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    let content = panel_content(&mut setup).expect("the panel shows the agent");
    assert_eq!(content.agent, "Claude Code");
    assert_eq!(content.place, "/home/u/proj");
    assert_eq!(content.state, PanelState::Done);
    assert_eq!(content.skipped, 2);
    assert_eq!(content.turns.len(), 2);
    assert!(content.turns[0].from_user);
    assert_eq!(
        content.turns[0].parts,
        [PanelPart::Text("find the bug".to_owned())]
    );
    assert_eq!(
        content.turns[1].parts,
        [
            PanelPart::Tool {
                name: "Bash".to_owned(),
                on: "cargo test".to_owned()
            },
            PanelPart::Text("The fix is in.".to_owned()),
        ]
    );

    // The agent writes on: the core is asked again and again, each time
    // with what the panel shows already, and what is shown stays.
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
    assert_eq!(panel_content(&mut setup), Some(content));

    // The session has grown: the panel shows the new answer.
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(200, "And the tests pass."));
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
    let content = panel_content(&mut setup).expect("the panel shows the agent");
    assert_eq!(
        content.turns[1].parts[1],
        PanelPart::Text("And the tests pass.".to_owned())
    );
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(200))]);

    // The agent has ended: the panel says that there is none.
    setup.core.agents.borrow_mut().clear();
    a_while(&mut setup);
    assert_eq!(panel_content(&mut setup), None);
    assert!(setup.cx.debug_bounds("agent-panel-empty").is_some());
}

#[gpui::test]
fn the_panel_is_for_the_pane_that_has_the_keyboard(cx: &mut TestAppContext) {
    // Panes 1 and 2; pane 2 has the keyboard and no agent, pane 1 has one.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);

    // The keyboard goes to pane 1: its agent is asked for at once, not at
    // the next round, and with nothing known, although a session is shown.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());

    // And back: what pane 1 said is not left standing beside pane 2.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    setup.cx.run_until_parked();
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);
}

#[gpui::test]
fn putting_the_panel_away_ends_the_questions_and_gives_up_what_it_showed(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(panel_content(&mut setup).is_some());
    setup.core.take();

    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(panel_content(&mut setup), None);
    a_while(&mut setup);
    a_while(&mut setup);
    assert!(agent_questions(&setup.core.take()).is_empty());

    // Brought out again it starts with nothing known.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());

    // And it asks once in a round, not once for every time it was brought
    // out: what asked before it was put away is gone.
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
}

#[gpui::test]
fn a_core_that_cannot_tell_what_runs_in_a_pane_leaves_the_panel_without_an_agent(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.core.agents_unknown.set(true);
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(panel_content(&mut setup), None);
    // It says that Mimir cannot tell, not that no agent runs there.
    assert!(setup.cx.debug_bounds("agent-panel-untold").is_some());
    assert!(setup.cx.debug_bounds("agent-panel-empty").is_none());
    // It is asked again all the same: the agent may start any moment.
    setup.core.take();
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);

    // An agent that was shown does not stay shown once the core cannot
    // tell any more: what stands in the panel is what is true now.
    setup.core.agents_unknown.set(false);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    a_while(&mut setup);
    assert!(panel_content(&mut setup).is_some());
    setup.core.agents_unknown.set(true);
    a_while(&mut setup);
    assert_eq!(panel_content(&mut setup), None);
    assert!(setup.cx.debug_bounds("agent-panel-untold").is_some());
}

#[gpui::test]
fn a_link_chosen_in_the_panel_is_handed_to_the_system_and_closing_the_panel_gives_the_keyboard_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    let panel = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_panel().clone());

    // The panel has checked the address and shown it; the window hands it
    // to the system and opens nothing itself.
    panel.update(setup.cx, |_, cx| {
        cx.emit(AgentPanelEvent::LinkChosen(
            "https://example.org/run/7".to_owned(),
        ))
    });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.cx.opened_url().as_deref(),
        Some("https://example.org/run/7")
    );

    // With the keyboard in the panel, its way out puts it away and the
    // keyboard is in the pane again.
    panel.update_in(setup.cx, |panel, window, cx| {
        gpui::Focusable::focus_handle(panel, cx).focus(window, cx)
    });
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(1, b"y")));
}

#[gpui::test]
fn a_link_chosen_in_a_pane_is_handed_to_the_system_and_nothing_is_sent_to_the_core(
    cx: &mut TestAppContext,
) {
    let setup = open(cx);
    let pane = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });
    assert_eq!(setup.cx.opened_url(), None);

    // The pane has found the address in what it shows and checked it; the
    // window hands it to the system, as it does for a link of the agent
    // panel, and opens nothing itself.
    pane.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::LinkChosen(
            "https://example.org/run/7".to_owned(),
        ))
    });
    setup.cx.run_until_parked();

    assert_eq!(
        setup.cx.opened_url().as_deref(),
        Some("https://example.org/run/7")
    );
    // Choosing an address is between the user and the system: the program
    // in the pane and the core hear nothing of it.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_page_takes_the_place_of_the_panel_too_and_gives_it_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("agent-panel").is_some());

    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("agent-panel").is_some());
    assert!(panel_shown(&mut setup));
}

#[test]
fn the_panel_is_as_wide_as_the_window_has_room_for() {
    // Its own width in a wide window, half of a narrower one, and never
    // narrower than it can be read.
    assert_eq!(workspace::agent_width(1700.), workspace::AGENT_WIDTH);
    assert_eq!(workspace::agent_width(700.), 350.);
    assert_eq!(workspace::agent_width(500.), workspace::AGENT_LEAST);
}

#[test]
fn a_width_the_user_chose_for_the_panel_is_held_to_what_the_window_allows() {
    // As it was chosen where the window has the room.
    assert_eq!(workspace::held_agent_width(600., 1700.), 600.);
    assert_eq!(workspace::held_agent_width(330., 1700.), 330.);
    // No wider than half the window, which may be smaller now than when
    // the width was chosen.
    assert_eq!(workspace::held_agent_width(900., 1700.), 850.);
    assert_eq!(workspace::held_agent_width(600., 1000.), 500.);
    // And never narrower than it can be read, which wins where the two
    // meet.
    assert_eq!(
        workspace::held_agent_width(100., 1700.),
        workspace::AGENT_LEAST
    );
    assert_eq!(
        workspace::held_agent_width(600., 500.),
        workspace::AGENT_LEAST
    );
    // With no width chosen it is the usual one, held the same way.
    assert_eq!(
        workspace::agent_width(1700.),
        workspace::held_agent_width(workspace::AGENT_WIDTH, 1700.)
    );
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

#[gpui::test]
fn the_agent_panel_comes_back_shown_and_as_wide_as_the_user_left_it(cx: &mut TestAppContext) {
    let last_run = PanelPlace {
        shown: true,
        width: Some(600.),
    };
    let mut setup = open_with_panel(cx, core_with_agent(), last_run);

    // It is there from the start, without its key: at the right edge, as
    // wide as it was, and the pane ends where it begins.
    assert!(panel_shown(&mut setup));
    let window = window_width(&mut setup);
    let panel = panel_bounds(&mut setup);
    assert!(near(panel.right(), window), "{panel:?}");
    assert!(near(panel.size.width, px(600.)), "{panel:?}");
    assert!(near(setup.pane_bounds(1).right(), panel.left()));
    // And it is fed like a panel that was brought out: the core is asked
    // as soon as a pane has the keyboard, and again and again after that.
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
    // The keyboard is in the pane, as after the key.
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(!panel_has_keyboard(&mut setup));
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // What the workspace says is to be kept is what it was given.
    assert_eq!(panel_place(&mut setup), last_run);

    // Its key puts it away as ever, and what is kept says so.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert_eq!(
        panel_place(&mut setup),
        PanelPlace {
            shown: false,
            width: Some(600.),
        }
    );
}

#[gpui::test]
fn an_agent_panel_that_was_left_put_away_stays_away_and_comes_out_as_wide_as_it_was(
    cx: &mut TestAppContext,
) {
    let last_run = PanelPlace {
        shown: false,
        width: Some(600.),
    };
    let mut setup = open_with_panel(cx, core_with_agent(), last_run);

    // Put away, and the core is asked nothing about what an agent said.
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    a_while(&mut setup);
    a_while(&mut setup);
    assert!(agent_questions(&setup.core.take()).is_empty());
    assert_eq!(panel_place(&mut setup), last_run);

    bring_panel_out(&mut setup);
    assert!(near(panel_width(&mut setup), px(600.)));
}

#[gpui::test]
fn with_nothing_remembered_the_agent_panel_is_put_away_and_has_its_usual_width(
    cx: &mut TestAppContext,
) {
    // What a file without the panel is read as.
    let mut setup = open_with_panel(cx, core_with_agent(), PanelPlace::default());
    assert!(!panel_shown(&mut setup));
    // And what a workspace that was given nothing says is to be kept: no
    // width is the user's until they drag the edge.
    assert_eq!(panel_place(&mut setup), PanelPlace::default());

    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    assert!(near(
        panel_width(&mut setup),
        px(workspace::agent_width(f32::from(window)))
    ));
    assert_eq!(
        panel_place(&mut setup),
        PanelPlace {
            shown: true,
            width: None,
        }
    );
}

#[gpui::test]
fn the_width_of_the_agent_panel_is_held_to_the_window_that_is_there_now(cx: &mut TestAppContext) {
    let last_run = PanelPlace {
        shown: true,
        width: Some(900.),
    };
    let mut setup = open_with_panel(cx, core_with_agent(), last_run);
    // The window of the test is wide enough for it.
    assert!(window_width(&mut setup) >= px(1800.));
    assert!(near(panel_width(&mut setup), px(900.)));

    // A smaller window: half of it, and the panes keep the other half
    // less the sidebar.
    setup.cx.simulate_resize(size(px(1000.), px(700.)));
    assert!(near(panel_width(&mut setup), px(500.)));
    assert!(near(setup.pane_bounds(1).right(), px(500.)));
    // Half of this one is less than the panel can be read at.
    setup.cx.simulate_resize(size(px(600.), px(700.)));
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));

    // What is kept is still what the user chose: the window may grow
    // again, and then the panel is as wide as they left it.
    assert_eq!(panel_place(&mut setup), last_run);
    setup.cx.simulate_resize(size(px(1920.), px(1080.)));
    assert!(near(panel_width(&mut setup), px(900.)));
}

#[gpui::test]
fn a_width_no_panel_can_have_is_not_used_wherever_it_comes_from(cx: &mut TestAppContext) {
    let mut setup = open_with_panel(cx, core_with_agent(), PanelPlace::default());
    let window = window_width(&mut setup);
    let usual = px(workspace::agent_width(f32::from(window)));
    let restore = |setup: &mut Setup, width: f32| {
        let place = PanelPlace {
            shown: true,
            width: Some(width),
        };
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.restore_agent_panel(place, window, cx)
            });
        setup.cx.run_until_parked();
    };

    // A place that never was in a file is checked like one that was: what
    // is no width leaves the panel its usual one, and is not kept.
    for nonsense in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -440., 0.] {
        restore(&mut setup, nonsense);

        assert!(panel_shown(&mut setup), "{nonsense}");
        assert!(near(panel_width(&mut setup), usual), "{nonsense}");
        assert_eq!(panel_place(&mut setup).width, None, "{nonsense}");
    }
    // A width that is one, but none the panel can have here, is held to
    // what it can have.
    restore(&mut setup, 12.);
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));
    restore(&mut setup, 9000.);
    assert!(near(panel_width(&mut setup), window / 2.));
}

#[gpui::test]
fn the_edge_of_the_agent_panel_follows_the_pointer(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let start = panel_width(&mut setup);
    assert!(near(start, px(workspace::AGENT_WIDTH)));
    let edge = panel_edge(&mut setup);

    // To the left the panel grows, and the pane ends where it begins.
    setup.press(edge);
    setup.drag_to(point(edge.x - px(60.), edge.y));
    assert!(near(panel_width(&mut setup), start + px(60.)));
    let panel = panel_bounds(&mut setup);
    assert!(near(panel.right(), window), "{panel:?}");
    assert!(near(setup.pane_bounds(1).right(), panel.left()));

    let narrower = point(edge.x + px(40.), edge.y + px(90.));
    setup.drag_to(narrower);
    setup.release(narrower);
    assert!(near(panel_width(&mut setup), start - px(40.)));

    // Released, it stays where it is.
    setup.move_to(point(edge.x - px(200.), edge.y));
    assert!(near(panel_width(&mut setup), start - px(40.)));
    // The press on the edge was no click into the pane or into the panel:
    // the keyboard is where it was.
    assert!(!panel_has_keyboard(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // The width the edge was left at is the one to keep.
    let kept = panel_place(&mut setup);
    assert!(kept.shown);
    let width = kept.width.expect("a width the user chose");
    assert!(near(px(width), start - px(40.)), "{width}");
}

#[gpui::test]
fn the_agent_panel_keeps_a_least_width_and_takes_no_more_than_half_the_window(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let edge = panel_edge(&mut setup);

    setup.press(edge);
    setup.drag_to(point(window - px(3.), edge.y));
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));

    // Far to the left, over the sidebar: the drag goes on there, and the
    // panes keep their half less the sidebar.
    setup.drag_to(point(px(5.), edge.y));
    assert!(near(panel_width(&mut setup), window / 2.));
    assert!(setup.pane_bounds(1).size.width > px(100.));
    setup.release(point(px(5.), edge.y));

    // What is kept is a width the panel had, not where the pointer went.
    let width = panel_place(&mut setup).width.expect("a width");
    assert!(near(px(width), window / 2.), "{width}");
}

#[gpui::test]
fn escape_puts_the_edge_of_the_agent_panel_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(80.), edge.y));
    assert!(near(panel_width(&mut setup), start + px(80.)));
    setup.core.take();

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    assert_eq!(panel_width(&mut setup), start);
    assert!(
        !typed_into_a_pane(&setup.core.take()),
        "the key was not input for the program"
    );
    // Only the drag is given up: the panel stays out, and nothing is kept
    // of a width the user did not leave it at.
    assert!(panel_shown(&mut setup));
    assert_eq!(panel_place(&mut setup).width, None);
    setup.drag_to(point(edge.x - px(120.), edge.y));
    assert_eq!(panel_width(&mut setup), start);
}

#[gpui::test]
fn a_drag_of_the_edge_of_the_agent_panel_ends_when_the_release_was_missed(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(100.), edge.y));
    let dragged = panel_width(&mut setup);
    assert!(near(dragged, start + px(100.)));

    // A move without a button: it was released outside the window.
    setup.move_to(point(edge.x - px(150.), edge.y));
    setup.drag_to(point(edge.x - px(300.), edge.y));

    assert_eq!(
        panel_width(&mut setup),
        dragged,
        "the edge stays where it was"
    );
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

#[gpui::test]
fn the_edge_of_the_agent_panel_is_where_the_last_of_several_moves_before_a_frame_put_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    let at = |left: f32| point(edge.x - px(left), edge.y);
    setup.press(edge);

    // Three moves before the window is drawn again. Each is worked out
    // from where the pointer is and from what was so when it took hold,
    // never from where the last frame had the edge: the edge does not run
    // ahead by the moves the frame has not shown yet.
    drag_through(&mut setup, &[at(30.), at(90.), at(150.)]);
    assert!(near(panel_width(&mut setup), start + px(150.)));
    assert!(near(
        setup.pane_bounds(1).right(),
        window - start - px(150.)
    ));

    // There and back within one frame.
    drag_through(&mut setup, &[at(-60.), at(20.), at(-40.)]);
    assert!(near(panel_width(&mut setup), start - px(40.)));

    // At the limits as well: to half the window and beyond it, and from
    // there to a place within the limits, all before one frame.
    let far_left = point(px(5.), edge.y);
    drag_through(&mut setup, &[at(200.), far_left]);
    assert!(near(panel_width(&mut setup), window / 2.));
    drag_through(&mut setup, &[far_left, at(300.), at(70.)]);
    assert!(near(panel_width(&mut setup), start + px(70.)));
    let far_right = point(window - px(2.), edge.y);
    drag_through(&mut setup, &[at(-20.), far_right, far_right]);
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));
    drag_through(&mut setup, &[far_right, at(10.)]);
    assert!(near(panel_width(&mut setup), start + px(10.)));

    setup.release(at(10.));
    let width = panel_place(&mut setup).width.expect("a width");
    assert!(near(px(width), start + px(10.)), "{width}");
    // Released is released, however the moves come.
    drag_through(&mut setup, &[at(100.), at(200.)]);
    assert!(near(panel_width(&mut setup), start + px(10.)));
}

#[gpui::test]
fn an_agent_panel_that_is_put_away_has_no_edge_and_comes_back_as_wide_as_it_was(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let edge = panel_edge(&mut setup);
    let wider = point(edge.x - px(50.), edge.y);
    setup.press(edge);
    setup.drag_to(wider);
    setup.release(wider);
    let wide = panel_width(&mut setup);

    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert!(near(setup.pane_bounds(1).right(), window));
    // Nothing to take hold of where the edge was.
    setup.press(wider);
    setup.drag_to(point(wider.x - px(100.), wider.y));
    setup.release(point(wider.x - px(100.), wider.y));
    assert!(!panel_shown(&mut setup));
    assert!(near(setup.pane_bounds(1).right(), window));

    bring_panel_out(&mut setup);
    assert_eq!(panel_width(&mut setup), wide);
}

#[gpui::test]
fn putting_the_agent_panel_away_gives_up_a_drag_of_its_edge(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(80.), edge.y));

    // The key puts the panel away while the pointer still holds its edge.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    // The pointer holds nothing any more: a move does not bring the panel
    // back or change what is kept of it.
    setup.drag_to(point(edge.x - px(200.), edge.y));
    assert!(!panel_shown(&mut setup));
    assert_eq!(panel_place(&mut setup), PanelPlace::default());

    bring_panel_out(&mut setup);
    assert_eq!(panel_width(&mut setup), start);
}

#[gpui::test]
fn the_header_of_a_pane_has_the_action_for_the_agent_panel_left_of_its_buttons(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    with_agents(&mut setup, &[1]);
    let header = setup.header_bounds(1);
    let action =
        button(&mut setup, 1, HeaderButton::AgentPanel).expect("a wide header shows the action");
    let split = button(&mut setup, 1, HeaderButton::SplitRight).expect("and every button");

    // It stands where the buttons begin and is as high as the header.
    assert!(near(action.right(), split.left()), "{action:?} {split:?}");
    assert!(near(action.top(), header.top()) && near(action.bottom(), header.bottom()));
    // It says what it is in a word, in both languages, so it is wider
    // than a button that is a sign alone: a sign and the word have room.
    for locale in ["en", "de"] {
        let word = mimir_ui::text("pane.agent_panel", locale);
        assert_eq!(word, "Agent", "{locale}");
        let letters = word.chars().count() as f32;
        assert!(
            action.size.width >= split.size.width + px(letters * 8.43),
            "{locale}: {action:?}"
        );
    }
    // And it leaves the title its room.
    assert!(action.left() >= header.left() + px(60.), "{action:?}");
    // A pane that is not there has none.
    assert_eq!(button(&mut setup, 9, HeaderButton::AgentPanel), None);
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

#[gpui::test]
fn the_action_for_the_agent_panel_stands_only_where_an_agent_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let places = |setup: &mut Setup, pane: u64| {
        [
            HeaderButton::SplitRight,
            HeaderButton::SplitDown,
            HeaderButton::Zoom,
            HeaderButton::Minimize,
            HeaderButton::Close,
        ]
        .map(|which| button(setup, pane, which))
    };
    let before = places(&mut setup, 1);
    assert!(before.iter().all(Option::is_some));

    // A shell without an agent: no action.
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    assert_eq!(button(&mut setup, 2, HeaderButton::AgentPanel), None);

    // An agent appears in pane 1: the action appears with the answer, at
    // pane 1 only, and the other buttons keep their places.
    with_agents(&mut setup, &[1]);
    let action = button(&mut setup, 1, HeaderButton::AgentPanel).expect("the action");
    let split = button(&mut setup, 1, HeaderButton::SplitRight).unwrap();
    assert!(near(action.right(), split.left()));
    assert_eq!(button(&mut setup, 2, HeaderButton::AgentPanel), None);
    assert_eq!(places(&mut setup, 1), before);

    // The agent goes: so does the action, with the next answer.
    with_agents(&mut setup, &[]);
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    assert_eq!(places(&mut setup, 1), before);
}

#[gpui::test]
fn the_action_stays_where_the_panel_is_out_and_the_key_works_on_every_pane(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard and no agent: the key brings the panel all
    // the same.
    bring_panel_out(&mut setup);
    assert!(panel_shown(&mut setup));
    // While it is out for pane 2, pane 2 has the action to put it away,
    // and pane 1 none.
    let action = button(&mut setup, 2, HeaderButton::AgentPanel).expect("the action stays");
    assert!(shows_panel_out(&mut setup, 2));
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    // A round of the core with no agent anywhere does not take it.
    with_agents(&mut setup, &[]);
    assert_eq!(
        button(&mut setup, 2, HeaderButton::AgentPanel),
        Some(action)
    );

    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    // Put away, it goes.
    assert_eq!(button(&mut setup, 2, HeaderButton::AgentPanel), None);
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

#[gpui::test]
fn the_action_in_a_header_brings_the_agent_panel_out_for_its_pane_and_puts_it_away(
    cx: &mut TestAppContext,
) {
    // Panes 1 and 2; pane 2 has the keyboard and no agent, pane 1 has one.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    // Both headers have the action: the core found an agent in each (that
    // of pane 2 has said nothing yet).
    with_agents(&mut setup, &[1, 2]);
    assert!(!shows_panel_out(&mut setup, 1));
    assert!(!shows_panel_out(&mut setup, 2));

    // Not the pane with the keyboard: the action is for its own pane. That
    // pane gets the keyboard, and the panel comes out with its agent.
    click_button(&mut setup, 1, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(panel_shown(&mut setup));
    assert!(setup.cx.debug_bounds("agent-panel").is_some());
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());
    assert!(!panel_has_keyboard(&mut setup));
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // The action says that the panel is out, at the pane it is out for and
    // at no other.
    assert!(shows_panel_out(&mut setup, 1));
    assert!(!shows_panel_out(&mut setup, 2));

    // The action of the other pane brings the panel to that pane: it stays
    // out, and what pane 1 said is not left standing.
    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(panel_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);
    assert!(shows_panel_out(&mut setup, 2));
    assert!(!shows_panel_out(&mut setup, 1));

    // The action of the pane the panel is out for puts it away, and the
    // keyboard stays in that pane.
    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    assert!(!shows_panel_out(&mut setup, 1));
    assert!(!shows_panel_out(&mut setup, 2));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(2, b"y")));

    // The key and the action do the same to the same panel.
    bring_panel_out(&mut setup);
    assert!(shows_panel_out(&mut setup, 2));
    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
}

#[gpui::test]
fn the_action_in_a_header_puts_the_panel_away_also_while_the_panel_has_the_keyboard(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    with_agents(&mut setup, &[1]);
    click_button(&mut setup, 1, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));

    click_button(&mut setup, 1, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();

    // A panel that is put away cannot keep the keyboard: the pane has it.
    assert!(!panel_shown(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
}

#[gpui::test]
fn the_focus_keys_lead_into_the_agent_panel_and_back_to_the_pane_they_came_from(
    cx: &mut TestAppContext,
) {
    // Pane 1 on the left, panes 2 and 3 above each other on the right;
    // pane 3 has the keyboard.
    let mut setup = open_one_beside_two(cx);
    bring_panel_out(&mut setup);
    assert!(!panel_has_keyboard(&mut setup));

    // No pane is further right than pane 3: the panel is what stands
    // there. The pane stays the one the panel is for.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(
        !typed_into_a_pane(&setup.core.take()),
        "what is typed in the panel is no input for a program"
    );

    // Right of the panel, above it and below it there is nothing.
    for key in ["ctrl-shift-right", "ctrl-shift-up", "ctrl-shift-down"] {
        setup.cx.simulate_keystrokes(key);
        assert!(panel_has_keyboard(&mut setup), "{key}");
        assert_eq!(setup.active(), Some(PaneId(3)), "{key}");
    }

    // The key for the left leads back to the pane the keyboard came from.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert!(!panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(3, b"y")));
    assert!(panel_shown(&mut setup), "the panel stays out");

    // From there the keys move between the panes as ever: a pane on the
    // right comes before the panel.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert_eq!(setup.active(), Some(PaneId(2)), "the upper of the two");
    assert!(!panel_has_keyboard(&mut setup));
    // And from pane 2 the way leads into the panel and back to pane 2,
    // not to the pane it led back to before.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert!(!panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("z");
    assert!(setup.core.take().contains(&input(2, b"z")));
}

#[gpui::test]
fn escape_in_the_agent_panel_puts_it_away_after_the_focus_key_led_there(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    assert!(!panel_shown(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(1, b"y")));
}

#[gpui::test]
fn the_focus_key_leads_into_no_panel_that_is_put_away_or_behind_a_page(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    // Put away: the key does nothing, as it did before there was a panel.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(!panel_has_keyboard(&mut setup));
    assert_eq!(setup.core.take(), [], "nor is the key typed");

    // Out, and a page in the place of the panes and of the panel: nobody
    // could see where the keyboard went.
    bring_panel_out(&mut setup);
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(!panel_has_keyboard(&mut setup));
    assert!(settings_shown(&mut setup), "the page stays");

    // Back at the panes the key leads into the panel again.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(!settings_shown(&mut setup));
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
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

#[gpui::test]
fn a_click_into_another_pane_asks_for_its_agent_at_once_and_a_late_answer_is_not_shown(
    cx: &mut TestAppContext,
) {
    // Panes 1 and 2; pane 2 has the keyboard and no agent, pane 1 has one.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    bring_panel_out(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);

    // A click into pane 1 gives it the keyboard: its agent is asked for
    // at once, before the next round, and shown.
    click_into_grid(&mut setup, 1);
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert_eq!(
        panel_answer(&mut setup),
        Some(PanelPart::Text("The fix is in.".to_owned()))
    );

    // The core is slow to tell what runs in pane 2. The keyboard goes
    // there and, before the answer is in, back to pane 1 with a click.
    setup.core.agent_hangs_for.set(Some(2));
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    click_into_grid(&mut setup, 1);
    assert_eq!(setup.active(), Some(PaneId(1)));
    // The open question about pane 2 does not hold back the one about
    // pane 1.
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);

    // The answer about pane 2 comes late: the panel is for pane 1, and
    // what pane 2's agent said is not shown beside it.
    let held = setup
        .core
        .held_agent
        .borrow_mut()
        .take()
        .expect("the question about pane 2 is held");
    let _ = held.send(Response::Agent {
        agent: Some(agent_report(300, "Pane two speaks.")),
    });
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(
        panel_answer(&mut setup),
        Some(PanelPart::Text("The fix is in.".to_owned()))
    );
}

#[gpui::test]
fn closing_a_pane_leaves_the_keyboard_in_the_agent_panel(cx: &mut TestAppContext) {
    // Panes 1, 2 and 3 side by side; pane 3 has the keyboard.
    let mut setup = open_three(cx);
    bring_panel_out(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));

    // Another pane goes: nothing changes for the panel.
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));

    // The pane the panel is for goes: the panel keeps the keyboard and is
    // for the pane that takes its place, which is asked about at once.
    setup.core.take();
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    setup.cx.simulate_keystrokes("x");
    assert!(
        !typed_into_a_pane(&setup.core.take()),
        "what is typed in the panel is no input for a program"
    );

    // The key for the left leads to the pane the panel is for now.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert!(!panel_has_keyboard(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(2, b"y")));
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

#[gpui::test]
fn closing_a_pane_leaves_the_keyboard_in_the_sidebar(cx: &mut TestAppContext) {
    // Panes 1, 2 and 3 side by side; the keyboard goes into the sidebar.
    let mut setup = open_three(cx);
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    setup
        .cx
        .update(|window, cx| gpui::Focusable::focus_handle(&sidebar, cx).focus(window, cx));
    setup.cx.run_until_parked();
    assert!(sidebar_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));

    // Another pane goes, then the active one: the sidebar keeps the
    // keyboard, and a neighbour is the active pane.
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert!(sidebar_has_keyboard(&mut setup));
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    let f = setup.cx.update(|window, cx| {
        let p = setup
            .workspace
            .read(cx)
            .pane_view(PaneId(2))
            .unwrap()
            .clone();
        (
            gpui::Focusable::focus_handle(p.read(cx), cx).is_focused(window),
            window.focused(cx).is_some(),
        )
    });
    eprintln!("DEBUG pane2 focused, any focused = {f:?}");
    assert!(sidebar_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));

    // A pane that has the keyboard and goes still hands it to a pane.
    setup.split_right(4);
    assert_eq!(setup.active(), Some(PaneId(4)));
    assert!(!sidebar_has_keyboard(&mut setup));
    setup.event(Event::PaneClosed { pane: PaneId(4) });
    assert!(!sidebar_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("z");
    assert!(setup.core.take().contains(&input(2, b"z")));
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

#[gpui::test]
fn the_sidebar_says_which_agent_runs_in_a_pane_and_what_it_does_and_its_lamp_counts_who_waits(
    cx: &mut TestAppContext,
) {
    use mimir_ui::theme::{AgentKind as Kind, AgentState as State};
    let mut setup = open_three(cx);
    // No agent anywhere: the rows are bare and nobody waits.
    assert_eq!(
        rows_with_agents(&mut setup),
        [(1, None, None), (2, None, None), (3, None, None)]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 0);

    *setup.core.states.borrow_mut() = vec![
        pane_agent(1, AgentKind::ClaudeCode, AgentState::Waiting),
        pane_agent(3, AgentKind::OpenCode, AgentState::Working),
    ];
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [
            (1, Some(Kind::ClaudeCode), Some(State::Waiting)),
            (2, None, None),
            (3, Some(Kind::OpenCode), Some(State::Working)),
        ]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 1);

    // What the agents do changes: the rows follow at the next round.
    *setup.core.states.borrow_mut() = vec![
        pane_agent(1, AgentKind::ClaudeCode, AgentState::Done),
        pane_agent(2, AgentKind::ClaudeCode, AgentState::Waiting),
        pane_agent(3, AgentKind::OpenCode, AgentState::Waiting),
    ];
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [
            (1, Some(Kind::ClaudeCode), Some(State::Done)),
            (2, Some(Kind::ClaudeCode), Some(State::Waiting)),
            (3, Some(Kind::OpenCode), Some(State::Waiting)),
        ]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 2);

    // An agent whose state is not known is named without a state: no mark
    // says more than Mimir knows.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(2, AgentKind::ClaudeCode, AgentState::Unknown)];
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [
            (1, None, None),
            (2, Some(Kind::ClaudeCode), None),
            (3, None, None)
        ]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 0);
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

#[gpui::test]
fn the_sidebar_shows_the_tool_an_agent_runs_and_its_duration_moves_with_the_clock(
    cx: &mut TestAppContext,
) {
    use mimir_proto::RunningTool;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let wall_ms = || {
        let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        u64::try_from(since_epoch.as_millis()).unwrap()
    };
    let running = |pane: u64, state: AgentState, call: &RunningTool| PaneAgent {
        running: Some(call.clone()),
        ..pane_agent(pane, AgentKind::ClaudeCode, state)
    };
    let mut setup = open_three(cx);
    // The call was written twelve and a half seconds ago, by the clock of
    // its host.
    let bash = RunningTool {
        name: "Bash".to_owned(),
        since_ms: Some(wall_ms() - 12_500),
    };
    *setup.core.states.borrow_mut() = vec![
        running(1, AgentState::Working, &bash),
        // It waits: a call the core named all the same is not shown.
        running(2, AgentState::Waiting, &bash),
        // It works, and no tool runs.
        pane_agent(3, AgentKind::ClaudeCode, AgentState::Working),
    ];
    a_round(&mut setup);
    let bash_for = |seconds: u64| Some(("Bash".to_owned(), Some(seconds)));
    assert_eq!(tool_in_sidebar(&mut setup, 1), bash_for(12));
    assert_eq!(tool_in_sidebar(&mut setup, 2), None);
    assert_eq!(tool_in_sidebar(&mut setup, 3), None);

    // A minute passes and the core names the same call: the duration has
    // moved by the clock of the window.
    setup.cx.executor().advance_clock(Duration::from_secs(60));
    setup.cx.run_until_parked();
    assert_eq!(tool_in_sidebar(&mut setup, 1), bash_for(72));
    // A second more, with no answer of the core in between.
    setup.cx.executor().advance_clock(Duration::from_secs(1));
    setup.cx.run_until_parked();
    assert_eq!(tool_in_sidebar(&mut setup, 1), bash_for(73));
    assert_eq!(
        mimir_ui::sidebar::format_duration(Duration::from_secs(73)),
        "1 min 13 s"
    );

    // The next call has no time that can be read: its name alone.
    let edit = RunningTool {
        name: "Edit".to_owned(),
        since_ms: None,
    };
    *setup.core.states.borrow_mut() = vec![running(1, AgentState::Working, &edit)];
    a_round(&mut setup);
    assert_eq!(
        tool_in_sidebar(&mut setup, 1),
        Some(("Edit".to_owned(), None))
    );

    // The agent is done: nothing runs.
    *setup.core.states.borrow_mut() = vec![running(1, AgentState::Done, &edit)];
    a_round(&mut setup);
    assert_eq!(tool_in_sidebar(&mut setup, 1), None);

    // An isolated pane shows it as any other: the sidebar is the user's own
    // view, and the name of a tool says no more than the state.
    setup.cx.dispatch_action(ToggleIsolation);
    let shut_off = isolated(&mut setup)[0];
    *setup.core.states.borrow_mut() = vec![running(shut_off, AgentState::Working, &bash)];
    a_round(&mut setup);
    assert_eq!(
        tool_in_sidebar(&mut setup, shut_off).map(|(name, _)| name),
        Some("Bash".to_owned())
    );
}

#[gpui::test]
fn a_core_that_cannot_say_what_the_agents_do_leaves_no_state_standing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() =
        vec![pane_agent(1, AgentKind::ClaudeCode, AgentState::Waiting)];
    a_round(&mut setup);
    assert_eq!(waiting_in_sidebar(&mut setup), 1);

    // The lamp says who waits now. An answer that is none says nothing
    // about any pane, and what stood there is not left standing as if it
    // were still true.
    setup.core.agents_unknown.set(true);
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [(1, None, None), (2, None, None)]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 0);

    // And once the core can say again, the rows are back.
    setup.core.agents_unknown.set(false);
    a_round(&mut setup);
    assert_eq!(waiting_in_sidebar(&mut setup), 1);
}

#[gpui::test]
fn the_core_is_asked_what_the_agents_do_all_the_time_and_once_in_a_round(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // From the start, without the agent panel and without anything the
    // user does: who waits is what Mimir is there to say.
    assert!(!panel_shown(&mut setup));
    let asked = setup.core.states_asked.get();
    assert!(asked >= 1);
    a_round(&mut setup);
    assert_eq!(setup.core.states_asked.get(), asked + 1);
    a_round(&mut setup);
    a_round(&mut setup);
    assert_eq!(setup.core.states_asked.get(), asked + 3);

    // The agent panel asks its own question beside it and changes nothing
    // about this one.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    a_round(&mut setup);
    assert_eq!(setup.core.states_asked.get(), asked + 4);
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

#[gpui::test]
fn a_client_is_told_which_agent_runs_in_a_pane_and_where_it_works(cx: &mut TestAppContext) {
    // Panes 1 and 2; the agent runs in pane 1, the keyboard is in pane 2.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));

    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });

    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::ClaudeCode,
                directory: Some("/home/u/proj".to_owned()),
            }),
        })
    );
    // The core was asked about that pane and no other.
    assert_eq!(
        setup.core.take(),
        [Request::Agent {
            pane: PaneId(1),
            known: None,
        }]
    );
}

#[gpui::test]
fn a_question_of_a_client_about_an_agent_leaves_the_agent_panel_as_it_is(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    // The panel shows the session, and from now on it asks only for what
    // is new.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    let shown = panel_content(&mut setup).expect("the panel shows the agent");
    setup.core.take();

    let agent = told_agent(&mut setup, 1);

    // The client's question is one of its own, beside the panel's.
    assert_eq!(agent.kind, AgentKind::ClaudeCode);
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    // The panel shows what it showed and asks on as before: a client
    // reads beside it, not through it.
    assert_eq!(panel_content(&mut setup), Some(shown));
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
}

#[gpui::test]
fn a_pane_without_an_agent_is_said_to_have_none_and_nothing_else(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));

    // The agent runs in pane 1. Pane 2 has none.
    let carried = carry(&mut setup, Tool::ReadAgent { pane: 2 });

    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 2,
            known: true,
            agent: None,
        })
    );
}

#[gpui::test]
fn an_agent_on_a_host_that_does_not_tell_where_it_works_is_named_without_a_directory(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            kind: AgentKind::OpenCode,
            directory: None,
            session: None,
        },
    );

    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });

    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::OpenCode,
                directory: None,
            }),
        })
    );
}

#[gpui::test]
fn a_core_that_cannot_tell_what_runs_in_a_pane_is_an_answer_that_says_so(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.agents_unknown.set(true);

    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });

    // Not a refusal: the tool was carried out, and nothing is known.
    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: false,
            agent: None,
        })
    );
}

#[gpui::test]
fn the_directory_of_an_agent_is_cleaned_before_it_leaves_the_window(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // A directory may hold characters that are no control characters and
    // still hide or turn the writing around; the core lets those through.
    let directory = "/home/u/\u{202e}desrever\u{200b}/proj";
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            directory: Some(directory.to_owned()),
            ..agent_report(100, "The fix is in.")
        },
    );

    let agent = told_agent(&mut setup, 1);

    // As the agent panel cleans what it shows: each such character is
    // replaced by the sign for it.
    assert_eq!(agent.directory, Some(cleaned(directory)));
    assert_eq!(
        agent.directory.as_deref(),
        Some("/home/u/\u{fffd}desrever\u{fffd}/proj")
    );
}

#[gpui::test]
fn a_directory_that_is_no_line_of_the_length_of_a_path_is_not_told_at_all(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let too_long = format!("/{}", "x".repeat(MAX_AGENT_DIRECTORY));

    for directory in ["/home/u/a\nb", "/home/u/a\tb", too_long.as_str(), ""] {
        setup.core.agents.borrow_mut().insert(
            1,
            AgentReport {
                directory: Some(directory.to_owned()),
                ..agent_report(100, "The fix is in.")
            },
        );

        let agent = told_agent(&mut setup, 1);

        // Not passed on changed, but not at all; which agent it is, is
        // told all the same.
        assert_eq!(agent.directory, None, "{directory:?}");
        assert_eq!(agent.kind, AgentKind::ClaudeCode, "{directory:?}");
    }

    // The longest path there is, is told.
    let longest = format!("/{}", "x".repeat(MAX_AGENT_DIRECTORY - 1));
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            directory: Some(longest.clone()),
            ..agent_report(100, "The fix is in.")
        },
    );
    assert_eq!(told_agent(&mut setup, 1).directory, Some(longest));
}

#[gpui::test]
fn which_agent_runs_in_a_pane_stays_in_the_window_if_the_pane_is_isolated_before_the_core_answers(
    cx: &mut TestAppContext,
) {
    // Pane 2 has the keyboard, and an agent runs in it.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(2, agent_report(100, "The fix is in."));
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::ReadAgent { pane: 2 };

    // The window asks the core, and the user isolates the pane before the
    // window has taken up what the core answered.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);

    // Refused as a pane that is not there, with nothing of the agent.
    let carried = answer.try_recv().expect("the window answered");
    assert!(refused_as_unknown(&carried), "{carried:?}");
    assert_eq!(carried, carry(&mut setup, Tool::ReadAgent { pane: 9 }));
    // Asked again, the core does not even hear of it.
    setup.core.take();
    assert_eq!(carried, carry(&mut setup, Tool::ReadAgent { pane: 2 }));
    assert_eq!(setup.core.take(), []);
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
            } => match self.gate.hello(*protocol, role, name) {
                Ok((client, welcome)) => {
                    self.client = Some(client);
                    welcome
                }
                Err(refused) => refused,
            },
            ClientMessage::Call { id, tool } => {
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

#[gpui::test]
fn nothing_out_of_the_session_of_an_agent_reaches_a_client(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // What the core reports for the agent panel: Claude Code in a
    // directory, with a session in which the user typed, the agent called
    // a tool and answered, and now waits for the user.
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            kind: AgentKind::ClaudeCode,
            directory: Some("/home/u/proj".to_owned()),
            session: Some(AgentSession {
                stamp: AgentStamp {
                    file: SESSION_FILE.to_owned(),
                    size: 4711,
                    modified_ms: 4712,
                },
                state: AgentState::Waiting,
                turns: vec![
                    AgentTurn {
                        from_user: true,
                        time_ms: Some(4713),
                        parts: vec![AgentPart::Text {
                            text: Said::new(TYPED_TO_THE_AGENT.to_owned()),
                        }],
                    },
                    AgentTurn {
                        from_user: false,
                        time_ms: Some(4714),
                        parts: vec![
                            AgentPart::Tool {
                                name: TOOL_OF_THE_AGENT.to_owned(),
                                on: Said::new(TARGET_OF_THE_TOOL.to_owned()),
                            },
                            AgentPart::Text {
                                text: Said::new(ANSWERED_BY_THE_AGENT.to_owned()),
                            },
                        ],
                    },
                ],
                damaged: 4715,
            }),
        },
    );

    // 1. The answer of the tool, as the window gives it to the gate: which
    // agent it is and where it works, and no third thing.
    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });
    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::ClaudeCode,
                directory: Some("/home/u/proj".to_owned()),
            }),
        })
    );
    nothing_of_the_session("the answer of the tool", &format!("{carried:?}"));

    // The rest of the way: the gate with its log, in front of what the
    // window said, and `mimir mcp` in front of the gate.
    let log = Arc::new(Entries::default());
    let window = Arc::new(WindowSaid {
        panes: panes_for_the_gate(&mut setup),
        carried,
    });
    let gate = Arc::new(Gate::with_clock(window, log.clone(), || 1_000));
    gate.set_settings(AccessSettings {
        enabled: true,
        levels: Levels::default(),
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime for the gate");
    let runtime = Rc::new(runtime);
    let lines = Rc::new(RefCell::new(Vec::new()));
    let call = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "read_agent",
            "arguments": {"pane": 1},
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
            },
        },
    });
    let mut input = call.to_string().into_bytes();
    input.push(b'\n');
    let mut output = Vec::new();
    serve(std::io::Cursor::new(input), &mut output, || {
        Ok(ToTheGate {
            gate: gate.clone(),
            runtime: runtime.clone(),
            client: None,
            lines: lines.clone(),
        })
    })
    .expect("the adapter ends when its input ends");

    // 2. The message on the wire: exactly this line.
    assert_eq!(
        *lines.borrow(),
        [concat!(
            r#"{"type":"agent","id":1,"pane":1,"known":true,"#,
            r#""agent":{"kind":"claude_code","directory":"/home/u/proj"}}"#
        )]
    );
    nothing_of_the_session("the message on the wire", &lines.borrow().join("\n"));

    // 3. What `mimir mcp` hands to the agent that called: the same two
    // things, as structure and as text.
    let result = String::from_utf8(output).expect("the output is text");
    let answer: serde_json::Value = serde_json::from_str(&result).expect("one answer");
    assert_eq!(answer["result"]["isError"], false, "{result}");
    assert_eq!(
        answer["result"]["structuredContent"]["agent"],
        serde_json::json!({"kind": "claude_code", "directory": "/home/u/proj"})
    );
    nothing_of_the_session("the result of mimir mcp", &result);

    // 4. The audit log: the tool, the pane and what became of the call.
    let entries = log.0.lock().unwrap().clone();
    let recorded: Vec<_> = entries
        .iter()
        .filter(|entry| entry.tool == "read_agent")
        .map(|entry| {
            (
                entry.level,
                entry.pane,
                entry.profile.clone(),
                entry.outcome,
            )
        })
        .collect();
    assert_eq!(
        recorded,
        [
            (Some(1), Some(1), None, AuditOutcome::Allowed),
            (Some(1), Some(1), None, AuditOutcome::Done),
        ]
    );
    nothing_of_the_session("the audit log", &format!("{entries:?}"));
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

#[gpui::test]
fn a_simple_command_is_asked_with_its_beginning_which_the_user_can_shorten(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{Check, Offer, Verdict as Answer};
    let mut setup = open_two(cx);
    let check = Check {
        words: command_words("git status"),
        ..Check::default()
    };
    let mut verdict = ask_with_check(
        &mut setup,
        1,
        Tool::RunCommand {
            pane: 1,
            command: "git status -s".into(),
        },
        check,
        Offer::Command,
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("git status -s"), "{asked}");
    assert!(asked.contains("claude-code"), "{asked}");
    assert!(setup.cx.debug_bounds("ai-question-pane").is_some());
    assert!(setup.cx.debug_bounds("ai-question-always").is_some());
    let count = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.question_word_count())
    };
    assert_eq!(count(&mut setup), 2);
    press(&mut setup, "ai-question-shorten");
    assert_eq!(count(&mut setup), 1);
    // One word is the least: nothing left to shorten.
    assert!(setup.cx.debug_bounds("ai-question-shorten").is_none());
    press(&mut setup, "ai-question-always");
    assert_eq!(verdict.try_recv().ok(), Some(Answer::CommandAlways(1)));
    assert_eq!(setup.core.take(), [], "the window only answers");
}

#[gpui::test]
fn a_dangerous_command_is_asked_with_a_warning_and_nothing_lasting(cx: &mut TestAppContext) {
    use mimir_core::access::{Check, Offer, Verdict as Answer};
    use mimir_core::command::Danger;
    let mut setup = open_two(cx);
    let check = Check {
        dangers: vec![Danger::Remove, Danger::Remote],
        ..Check::default()
    };
    let mut verdict = ask_with_check(
        &mut setup,
        1,
        Tool::RunCommand {
            pane: 1,
            command: "ssh host rm -rf /tmp/x".into(),
        },
        check,
        Offer::Once,
    );
    let asked = question(&mut setup).expect("the window asks");
    let warned = asked.contains("Warning") || asked.contains("Warnung");
    assert!(warned, "{asked}");
    assert!(asked.contains("rm"), "{asked}");
    assert!(setup.cx.debug_bounds("ai-question-pane").is_none());
    assert!(setup.cx.debug_bounds("ai-question-always").is_none());
    assert!(setup.cx.debug_bounds("ai-question-shorten").is_none());
    press(&mut setup, "ai-question-allow");
    assert_eq!(verdict.try_recv().ok(), Some(Answer::Once));
}

#[gpui::test]
fn the_question_before_enter_shows_the_line_as_shown_with_keys_named(cx: &mut TestAppContext) {
    use mimir_core::access::{Check, Offer};
    let mut setup = open_two(cx);
    let check = Check {
        shown: Some("user@host:~$ make\u{1b}[2J".into()),
        ..Check::default()
    };
    let verdict = ask_with_check(
        &mut setup,
        1,
        Tool::SendEnter { pane: 1 },
        check,
        Offer::Once,
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("user@host:~$ make"), "{asked}");
    assert!(!asked.contains('\u{1b}'), "{asked}");
    drop(verdict);
}

#[gpui::test]
fn run_command_empties_the_input_line_then_writes_the_command_and_enter(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.take();
    let carried = carry(
        &mut setup,
        Tool::RunCommand {
            pane: 1,
            command: "git status".into(),
        },
    );
    assert!(
        matches!(
            carried,
            Ok(Carried::Changed(Change::CommandRun { pane: 1 }))
        ),
        "{carried:?}"
    );
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"\x05\x15git status\r".to_vec(),
        }]
    );
    let note = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .unwrap_or_default();
    assert!(note.contains('1'), "{note}");
    assert!(
        !note.contains("git status"),
        "the window says where, not what"
    );
}

#[gpui::test]
fn the_window_asks_the_core_whether_the_shell_waits_and_reads_the_cursor_line(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.take();
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::ShellWaits {
                    pane: 1,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    // The fake core says nothing that is an answer: nobody can tell.
    assert_eq!(answer.try_recv().ok(), Some(None));
    assert_eq!(setup.core.take(), [Request::ShellWaits { pane: PaneId(1) }]);

    // An isolated pane: not asked, and no line.
    setup.cx.dispatch_action(ToggleIsolation);
    let active = setup.active().unwrap().0;
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::ShellWaits {
                    pane: active,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(answer.try_recv().ok(), Some(None));
    assert_eq!(setup.core.take(), []);
    let (reply, mut line) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::CursorLine {
                    pane: active,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(line.try_recv().ok(), Some(None));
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

/// What the gate asks the window for text of level 3 (owner's decision
/// D5): whether the program of a pane took the paste marks, as the
/// terminal of the pane saw it, and the text as pasted text alone. An
/// isolated pane is told nothing and gets nothing.
#[gpui::test]
fn the_window_says_whether_a_program_takes_pasted_text_and_writes_text_only_as_a_paste(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?2004h".to_vec(),
    });
    assert_eq!(bracketed(&mut setup, 1), Some(true));
    assert_eq!(bracketed(&mut setup, 2), Some(false));
    assert_eq!(bracketed(&mut setup, 9), None);

    setup.core.take();
    let (reply, _answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::WriteAsPaste {
                    pane: 1,
                    text: "yes".to_owned(),
                    reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [Request::PasteAsText {
            pane: PaneId(1),
            text: "yes".to_owned(),
        }]
    );

    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    let active = setup.active().unwrap().0;
    setup.event(Event::Output {
        pane: PaneId(active),
        bytes: b"\x1b[?2004h".to_vec(),
    });
    assert_eq!(bracketed(&mut setup, active), None);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::WriteAsPaste {
                    pane: active,
                    text: "yes".to_owned(),
                    reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert!(
        matches!(answer.try_recv(), Ok(Err(refusal)) if refusal.code == RefusalCode::UnknownPane)
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_developer_mode_is_marked_at_the_top_of_the_window_while_it_is_on(cx: &mut TestAppContext) {
    use mimir_core::access::DeveloperMode;
    let setup = open_two(cx);
    assert!(setup.cx.debug_bounds("developer-mark").is_none());
    let on = mimir_ui::ai_page::AiState {
        developer: DeveloperMode {
            on: true,
            ssh: true,
            off_at_start: false,
        },
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(on, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("developer-mark").is_some());
    let mark = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.developer_mark())
        .unwrap();
    assert!(mark.contains("SSH"), "{mark}");
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(access_on(), 1_766_160_001_000, cx)
    });
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("developer-mark").is_none());
}

#[gpui::test]
fn the_lamp_brings_out_the_inbox_in_the_place_of_the_agent_panel(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() =
        vec![pane_agent(1, AgentKind::ClaudeCode, AgentState::Waiting)];
    a_round(&mut setup);

    choose_in_sidebar(&mut setup, SidebarEvent::InboxRequested);

    let (inbox_shown, panel_out_for_2, listed) =
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            (
                workspace.inbox_shown(),
                workspace.agent_panel_out_for(PaneId(2)),
                workspace
                    .inbox()
                    .read(cx)
                    .entries()
                    .iter()
                    .map(|entry| entry.pane)
                    .collect::<Vec<_>>(),
            )
        });
    assert!(inbox_shown);
    // The side shows the inbox and no agent of a pane.
    assert!(!panel_out_for_2);
    assert_eq!(listed, [PaneId(1)]);
    assert!(setup.cx.debug_bounds("inbox").is_some());
    assert!(setup.cx.debug_bounds("agent-panel").is_none());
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
        .list::<serde_json::Value>(mimir_ui::pane_names::KIND)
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

#[gpui::test]
fn the_rename_key_opens_a_field_in_the_header_and_enter_keeps_the_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    setup.core.take();

    setup.cx.simulate_keystrokes("ctrl-shift-r");

    // The field stands in the header, where the title stood, and is empty:
    // the pane has no name yet.
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    let field = setup
        .cx
        .debug_bounds("pane-name-field")
        .expect("the field is shown");
    let header = setup.header_bounds(1);
    assert!(header.contains(&field.center()), "{field:?} in {header:?}");

    setup.cx.simulate_input("build");
    setup.cx.simulate_keystrokes("enter");

    assert_eq!(naming_of(&mut setup), None, "Enter closes the field");
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "build".to_owned())]);
    // The title of the program follows the name, quieter.
    assert!(setup.cx.debug_bounds("pane-title-behind-name").is_some());
    // What is said to AI clients is still the title: the name is the
    // user's.
    let label = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_label(PaneId(1)));
    assert_eq!(label.as_deref(), Some("vim notes.txt"));
    // Nothing typed into the field reached the program.
    assert!(
        !setup
            .core
            .take()
            .iter()
            .any(|request| matches!(request, Request::Input { .. })),
        "the name is no input"
    );
    // The pane has the keyboard again.
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // The name is kept with the session.
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("build")
    );

    // The field opens again with the name the pane has.
    setup.cx.simulate_keystrokes("ctrl-shift-r");
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), "build".to_owned())));
}

#[gpui::test]
fn escape_in_the_field_keeps_the_old_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");

    setup.cx.simulate_keystrokes("ctrl-shift-r");
    setup.cx.simulate_input("other");
    setup.cx.simulate_keystrokes("escape");

    assert_eq!(naming_of(&mut setup), None);
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("build")
    );
}

#[gpui::test]
fn an_empty_name_removes_the_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");

    // The old name is selected: one key takes it away.
    setup.cx.simulate_keystrokes("ctrl-shift-r");
    setup.cx.simulate_keystrokes("backspace");
    setup.cx.simulate_keystrokes("enter");

    let name = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_name(PaneId(1)).map(str::to_owned)
    });
    assert_eq!(name, None);
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("Shell"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "Shell".to_owned())]);
    assert_eq!(kept_name(directory.path(), &local("pane-1")), None);
    // Removed with a mark, not without a trace.
    let entries = name_entries(directory.path());
    assert_eq!(entries.len(), 1);
    assert!(entries[0].deleted.is_some());
}

#[gpui::test]
fn the_field_takes_no_character_a_name_may_not_have(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.cx.write_to_clipboard(ClipboardItem::new_string(
        "  db\u{202e}-prod\u{200b}  ".into(),
    ));

    setup.cx.simulate_keystrokes("ctrl-shift-r");
    setup.cx.simulate_keystrokes("ctrl-v");
    assert_eq!(
        naming_of(&mut setup),
        Some((PaneId(1), "  db-prod  ".to_owned()))
    );
    setup.cx.simulate_keystrokes("enter");

    // Space at the edges falls away.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("db-prod"));
}

#[gpui::test]
fn a_name_comes_back_with_its_session_after_a_restart(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    {
        let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
        setup.announce(1);
        name_active_pane(&mut setup, "build");
    }

    // The next run finds the session and the name kept for it.
    let mut setup = open_with_names(
        cx,
        FirstPanes::Sessions(vec!["pane-1".to_owned()]),
        directory.path(),
    );
    setup.announce(1);

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "build".to_owned())]);
}

#[gpui::test]
fn a_new_session_does_not_inherit_a_name_left_from_one_that_is_gone(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    // A name left from a session of the same name that is gone: the
    // listing of the sessions at the start may not have been complete.
    pane_names_in(directory.path())
        .put(&local("pane-1"), "old")
        .expect("kept");

    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("Shell"));
    assert_eq!(kept_name(directory.path(), &local("pane-1")), None);
}

#[gpui::test]
fn closing_a_pane_removes_its_name_from_the_disk(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");
    setup.split_right(2);
    name_active_pane(&mut setup, "logs");

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(kept_name(directory.path(), &local("pane-1")), None);
    assert_eq!(
        kept_name(directory.path(), &local("pane-2")).as_deref(),
        Some("logs")
    );
    let marks = name_entries(directory.path())
        .iter()
        .filter(|entry| entry.deleted.is_some())
        .count();
    assert_eq!(marks, 1, "the name of the closed pane leaves a mark");
    assert_eq!(sidebar_of(&mut setup).0, [(2, "logs".to_owned())]);
}

#[gpui::test]
fn a_pane_without_a_kept_session_keeps_its_name_only_for_the_run(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Plain, directory.path());
    setup.announce(1);

    name_active_pane(&mut setup, "build");

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert!(
        name_entries(directory.path()).is_empty(),
        "nothing is written for a pane whose program ends with Mimir"
    );
}

#[gpui::test]
fn the_context_menu_of_a_pane_opens_the_field_too(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let pane = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });

    pane.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::RenameRequested)
    });
    setup.cx.run_until_parked();

    // The field opens in the header of the pane whose menu it was, and
    // that pane is the active one.
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_input("left");
    setup.cx.simulate_keystrokes("enter");
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("left"));
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("Shell"));
}

#[gpui::test]
fn a_pane_on_a_host_named_before_its_session_is_known_keeps_the_name_with_it(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Plain, directory.path());
    setup.announce(1);
    setup.split_right(2);
    connect_to_build_box(&mut setup);
    let key = mimir_ui::pane_names::SessionKey::host(build_box().id, SESSION_ON_HOST);

    // Named before the host has said which session keeps the pane: only
    // for the run so far.
    name_active_pane(&mut setup, "deploy");
    assert_eq!(heading_of(&mut setup, 3).as_deref(), Some("deploy"));
    assert!(name_entries(directory.path()).is_empty());

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    assert_eq!(kept_name(directory.path(), &key).as_deref(), Some("deploy"));

    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert_eq!(kept_name(directory.path(), &key), None);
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

#[gpui::test]
fn the_gate_is_told_the_name_the_user_gave_a_pane_beside_its_title(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("vim notes.txt".into()),
    });

    name_active_pane(&mut setup, "build");
    let panes = panes_for_the_gate(&mut setup);

    assert_eq!(panes.len(), 2);
    assert_eq!(panes[0].pane, 1);
    // A pane without a name has none.
    assert_eq!(panes[0].name, None);
    assert_eq!(panes[1].pane, 2);
    assert_eq!(panes[1].name.as_deref(), Some("build"));
    // The title stays what the program set.
    assert_eq!(panes[1].title, "vim notes.txt");
    // Telling the gate is nothing for a program.
    setup.core.take();
    panes_for_the_gate(&mut setup);
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_client_is_told_who_waits_in_the_order_of_the_inbox_and_nothing_more(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    // Waiting proven by the hooks of panes on this machine: only such a
    // waiting is told to a client (owner's decision D11).
    *setup.core.states.borrow_mut() = vec![hooked(waiting_in(3, Some("/home/u/a")))];
    a_round(&mut setup);
    *setup.core.states.borrow_mut() = vec![
        hooked(waiting_in(1, Some("/home/u/b"))),
        hooked(waiting_in(3, Some("/home/u/a"))),
        pane_agent(2, AgentKind::OpenCode, AgentState::Working),
    ];
    a_round(&mut setup);
    let host = this_machine(&mut setup);
    setup.core.take();

    let answer = carry(&mut setup, Tool::ReadInbox {});

    // Pane 3 has waited longer than pane 1. The agent that works is not
    // in it.
    assert_eq!(
        answer,
        Ok(Carried::Inbox(vec![
            WaitingInfo {
                pane: 3,
                agent: AgentKind::ClaudeCode,
                host: host.clone(),
            },
            WaitingInfo {
                pane: 1,
                agent: AgentKind::ClaudeCode,
                host,
            },
        ]))
    );
    // Reading who waits shows nothing and asks the core nothing.
    assert!(!inbox_shown(&mut setup));
    assert_eq!(setup.core.take(), []);
}

/// A waiting that no hooks prove is told to no client, whether there are
/// isolated panes or not (owner's decision D11 with finding G11): told
/// only where an isolated agent could not be behind it, its absence would
/// say where one works.
#[gpui::test]
fn a_waiting_not_proven_by_hooks_is_told_to_no_client_with_or_without_isolated_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    // Without an isolated pane: a waiting read from session files is told
    // to nobody, wherever its agent works; one proven by hooks is told.
    *setup.core.states.borrow_mut() = vec![
        waiting_in(1, None),
        waiting_in(2, Some("/home/u/other")),
        hooked(waiting_in(3, Some("/home/u/my-proj"))),
    ];
    a_round(&mut setup);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(waiting_for_a_client(&mut setup), [3]);

    // Pane 3 has the keyboard; the user isolates it. Its agent works where
    // Claude Code keeps the sessions of pane 1 as well ("my.proj" and
    // "my-proj" share a place): the answer for panes 1 and 2 is the same
    // as before, so it tells nothing of where the isolated agent works.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [3]);
    *setup.core.states.borrow_mut() = vec![
        waiting_in(1, Some("/home/u/my.proj")),
        waiting_in(2, Some("/home/u/other")),
        working_in(3, Some("/home/u/my-proj")),
    ];
    a_round(&mut setup);
    assert_eq!(waiting_for_a_client(&mut setup), Vec::<u64>::new());

    // Proven by hooks: told, wherever the agent works and whatever works
    // in the isolated pane.
    *setup.core.states.borrow_mut() = vec![
        hooked(waiting_in(1, Some("/home/u/my.proj"))),
        hooked(waiting_in(2, None)),
        hooked(working_in(3, Some("/home/u/my-proj"))),
    ];
    a_round(&mut setup);
    assert_eq!(waiting_for_a_client(&mut setup), [1, 2]);

    // An isolated pane that waits is not told itself.
    *setup.core.states.borrow_mut() = vec![
        hooked(waiting_in(1, Some("/home/u/a"))),
        hooked(waiting_in(3, Some("/home/u/b"))),
    ];
    a_round(&mut setup);
    assert_eq!(waiting_for_a_client(&mut setup), [1]);
    // The user still sees everyone in the inbox.
    let listed = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.inbox().read(cx).entries().len()
    });
    assert_eq!(listed, 2);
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

#[gpui::test]
fn list_panes_tells_each_agent_by_the_rule_of_read_inbox_and_the_hooks_of_this_machine(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    // Pane 3 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [3]);
    // Pane 1 waits by its hooks, pane 2 by a session file; both work
    // where the isolated agent keeps its sessions.
    *setup.core.states.borrow_mut() = vec![
        PaneAgent {
            from_hooks: true,
            subagents: 2,
            waits_for: Some(mimir_proto::WaitsFor::Permission),
            ..waiting_in(1, Some("/home/u/my.proj"))
        },
        waiting_in(2, Some("/home/u/my.proj")),
        working_in(3, Some("/home/u/my-proj")),
    ];
    a_round(&mut setup);

    let told = agents_for_the_gate(&mut setup);

    assert_eq!(
        told,
        [
            // Proven by the hooks of a pane on this machine: told whole.
            (
                1,
                Some(AgentStatus {
                    kind: AgentKind::ClaudeCode,
                    state: AgentState::Waiting,
                    waits_for: Some(mimir_proto::WaitsFor::Permission),
                    subagents: 2,
                    from_hooks: true,
                })
            ),
            // It could be the isolated agent's session: unknown, and no
            // more.
            (
                2,
                Some(AgentStatus {
                    kind: AgentKind::ClaudeCode,
                    state: AgentState::Unknown,
                    waits_for: None,
                    subagents: 0,
                    from_hooks: false,
                })
            ),
            // The isolated pane is handed to the gate to be counted, with
            // nothing of its agent, its tmux or its folder.
            (3, None),
        ]
    );
    let panes = panes_for_the_gate(&mut setup);
    assert!(!panes[2].tmux && panes[2].folder.is_none());
    // read_inbox follows the same rule.
    assert_eq!(waiting_for_a_client(&mut setup), [1]);

    // Without the isolation the same: a state no hooks prove is unknown
    // to every client, isolated panes or not (owner's decision D11), so
    // that the difference tells nothing.
    setup.cx.dispatch_action(ToggleIsolation);
    let told = agents_for_the_gate(&mut setup);
    let states: Vec<Option<AgentState>> = told.iter().map(|(_, agent)| told_state(agent)).collect();
    assert_eq!(
        states,
        [
            Some(AgentState::Waiting),
            Some(AgentState::Unknown),
            Some(AgentState::Unknown)
        ]
    );
}

#[gpui::test]
fn hooks_of_a_pane_on_an_ssh_host_do_not_prove_its_state_to_a_client(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard; the user isolates it, then opens pane 3 on
    // a host.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    connect_to_build_box(&mut setup);
    *setup.core.states.borrow_mut() = vec![
        PaneAgent {
            from_hooks: true,
            ..waiting_in(1, None)
        },
        working_in(2, Some("/home/u/a")),
        PaneAgent {
            from_hooks: true,
            ..waiting_in(3, None)
        },
    ];
    a_round(&mut setup);

    let told = agents_for_the_gate(&mut setup);
    let states: Vec<(u64, Option<AgentState>)> = told
        .iter()
        .map(|(pane, agent)| (*pane, told_state(agent)))
        .collect();

    // Hooks from the host could come from any process there: they count
    // as a session file, and a directory that is not known could be the
    // isolated agent's. The hooks of pane 1, on this machine, are proven.
    assert!(
        states.contains(&(1, Some(AgentState::Waiting))),
        "{states:?}"
    );
    assert!(
        states.contains(&(3, Some(AgentState::Unknown))),
        "{states:?}"
    );
    assert!(states.contains(&(2, None)), "{states:?}");
    assert_eq!(waiting_for_a_client(&mut setup), [1]);
}

#[gpui::test]
fn the_gate_hears_the_agents_whenever_they_change_with_the_panes_on_a_host(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let heard: Rc<RefCell<Vec<HeardAgents>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let heard = heard.clone();
        setup.workspace.update(setup.cx, |workspace, _| {
            workspace.tell_agents_to(move |agents, remote| {
                let panes = agents.iter().map(|agent| agent.pane.0).collect();
                heard
                    .borrow_mut()
                    .push((panes, remote.into_iter().collect()));
            })
        });
    }
    // Told at once, with what is known now: nothing.
    assert_eq!(*heard.borrow(), [(Vec::new(), Vec::new())]);

    *setup.core.states.borrow_mut() = vec![
        working_in(1, Some("/home/u/a")),
        waiting_in(3, Some("/home/u/b")),
    ];
    a_round(&mut setup);
    // The same answer again changes nothing and is not told again.
    a_round(&mut setup);

    let heard = heard.borrow();
    assert_eq!(heard.len(), 2, "{heard:?}");
    let (mut panes, remote) = heard[1].clone();
    panes.sort_unstable();
    assert_eq!(panes, [1, 3]);
    // Pane 3 is on the host of the profile.
    assert_eq!(remote, [3]);
}

#[gpui::test]
fn list_panes_names_the_folder_of_a_pane_by_its_id(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("mimir", Some(PaneId(1)), cx)
        })
        .expect("a folder");

    let panes = panes_for_the_gate(&mut setup);

    assert_eq!(panes[0].pane, 1);
    assert_eq!(panes[0].folder.as_deref(), Some(folder.as_str()));
    assert_eq!(panes[1].folder, None);
    // The id is the one list_folders gives.
    match carry(&mut setup, Tool::ListFolders {}) {
        Ok(Carried::Folders(folders)) => assert_eq!(folders[0].folder, folder),
        other => panic!("not the folders: {other:?}"),
    }
}

#[gpui::test]
fn the_inbox_is_shown_for_a_client_and_the_keyboard_stays_where_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() = vec![waiting_in(1, Some("/home/u/a"))];
    a_round(&mut setup);

    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );

    assert!(inbox_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_some());
    assert!(!inbox_has_keyboard(&mut setup));
    // The pane that had the keyboard has it still.
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(2, b"x")));

    // Again: nothing changes.
    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert!(inbox_shown(&mut setup));
    assert!(!inbox_has_keyboard(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(2, b"y")));
}

#[gpui::test]
fn the_inbox_shown_for_a_client_leaves_a_page_where_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );

    // The page stays, with the keyboard; the inbox waits behind it.
    assert!(settings_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_none());
    assert!(!inbox_has_keyboard(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_some());
    assert!(!inbox_has_keyboard(&mut setup));
}

#[gpui::test]
fn the_agent_panel_is_shown_for_a_pane_as_focus_pane_would_and_is_no_toggle(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 1 }),
        Ok(Carried::Changed(Change::Minimized { pane: 1 }))
    );
    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );

    assert_eq!(
        carry(&mut setup, Tool::ShowAgentPanel { pane: 1 }),
        Ok(Carried::Changed(Change::AgentPanelShown { pane: 1 }))
    );

    // The pane is back and active, and the panel shows its agent in the
    // place of the inbox.
    assert_eq!(minimised(&mut setup), Vec::<u64>::new());
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(panel_out_for(&mut setup, 1));
    assert!(!inbox_shown(&mut setup));
    // A second call leaves the panel out.
    assert_eq!(
        carry(&mut setup, Tool::ShowAgentPanel { pane: 1 }),
        Ok(Carried::Changed(Change::AgentPanelShown { pane: 1 }))
    );
    assert!(panel_out_for(&mut setup, 1));
    assert!(panel_shown(&mut setup));
    // The pane has the keyboard, as with focus_pane.
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
}

#[gpui::test]
fn hiding_the_agent_panel_for_a_client_gives_the_keyboard_back_to_the_pane(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    // Nothing is out: nothing changes.
    assert_eq!(
        carry(&mut setup, Tool::HideAgentPanel {}),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert!(!panel_shown(&mut setup));

    bring_panel_out(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::HideAgentPanel {}),
        Ok(Carried::Changed(Change::AgentPanelHidden {}))
    );

    assert!(!panel_shown(&mut setup));
    assert!(!panel_has_keyboard(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));

    // The inbox in the place of the panel goes the same way.
    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );
    assert!(inbox_shown(&mut setup));
    assert_eq!(
        carry(&mut setup, Tool::HideAgentPanel {}),
        Ok(Carried::Changed(Change::AgentPanelHidden {}))
    );
    assert!(!inbox_shown(&mut setup));
    assert!(!panel_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_none());
}

#[gpui::test]
fn the_agent_panel_of_an_isolated_pane_is_refused_like_that_of_a_missing_one(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);

    let isolated = carry(&mut setup, Tool::ShowAgentPanel { pane: 2 });
    let missing = carry(&mut setup, Tool::ShowAgentPanel { pane: 9 });

    assert!(refused_as_unknown(&isolated), "{isolated:?}");
    assert_eq!(isolated, missing);
    assert!(!panel_shown(&mut setup));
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

#[gpui::test]
fn a_pane_whose_shell_waits_closes_without_a_question(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(true)));

    close_key(&mut setup);

    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
    assert_eq!(close_choice_of(&mut setup, 1), None);
    assert!(setup.cx.debug_bounds("close-question").is_none());
}

#[gpui::test]
fn a_pane_with_a_program_asks_and_closes_only_after_close(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.shell_waits.set(Some(Some(false)));

    close_key(&mut setup);

    // Nothing is closed while the question stands in the pane.
    assert_eq!(setup.core.take(), [Request::ShellWaits { pane: PaneId(1) }]);
    assert!(setup.cx.debug_bounds("close-question").is_some());
    assert_eq!(close_choice_of(&mut setup, 1), Some(CloseChoice::Cancel));
    // The key again asks nothing more while the question stands.
    close_key(&mut setup);
    assert_eq!(setup.core.take(), []);
    // Keys answer the question and do not reach the program.
    setup.cx.simulate_keystrokes("x left");
    assert_eq!(setup.core.take(), []);
    assert_eq!(close_choice_of(&mut setup, 1), Some(CloseChoice::Close));

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(1) }]);
    assert_eq!(close_choice_of(&mut setup, 1), None);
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

#[gpui::test]
fn a_pane_whose_host_cannot_tell_asks_too(cx: &mut TestAppContext) {
    asks_where_nobody_can_tell(cx, Some(None));
}

#[gpui::test]
fn a_pane_whose_core_gives_no_answer_asks_too(cx: &mut TestAppContext) {
    asks_where_nobody_can_tell(cx, None);
}

#[gpui::test]
fn enter_on_the_fresh_question_closes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();

    // Typing that was under way: Enter takes "Cancel".
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert_eq!(close_choice_of(&mut setup, 1), None);
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn escape_cancels_the_question_before_closing(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();
    setup.cx.simulate_keystrokes("left left");

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert_eq!(close_choice_of(&mut setup, 1), None);
    // Afterwards keys go to the program again.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn detach_in_the_question_lets_the_pane_go_and_its_session_run_on(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();
    assert_eq!(
        close_choices_of(&mut setup, 1),
        [CloseChoice::Close, CloseChoice::Detach, CloseChoice::Cancel]
    );

    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    // The user is told that the session runs on.
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains("pane-1"), "{note}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_without_a_session_offers_no_detach(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    assert!(!detachable(&mut setup, 1));

    close_key(&mut setup);

    assert_eq!(
        close_choices_of(&mut setup, 1),
        [CloseChoice::Close, CloseChoice::Cancel]
    );
    assert!(setup.cx.debug_bounds("close-answer-detach").is_none());
    setup.core.take();
    // Asked from the menu all the same, nothing is closed.
    setup.cx.simulate_keystrokes("escape");
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });
    view.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::DetachRequested)
    });
    setup.cx.run_until_parked();
    assert_eq!(setup.core.take(), []);
    assert!(says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_kept_in_a_session_on_a_host_offers_detach(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.core.shell_waits.set(Some(Some(false)));
    // Before the host said that it keeps the pane in a session: no.
    assert!(!detachable(&mut setup, 3));

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    assert!(detachable(&mut setup, 3));
    setup.core.take();
    close_key(&mut setup);
    setup.core.take();

    assert_eq!(
        close_choices_of(&mut setup, 3),
        [CloseChoice::Close, CloseChoice::Detach, CloseChoice::Cancel]
    );
    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();
    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(3) }]);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains(SESSION_ON_HOST), "{note}");
    assert!(note.contains("Build box"), "{note}");
}

#[gpui::test]
fn a_pane_on_a_host_without_a_session_offers_no_detach(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });
    setup.core.take();
    setup.core.shell_waits.set(Some(None));

    close_key(&mut setup);

    assert!(!detachable(&mut setup, 3));
    assert_eq!(
        close_choices_of(&mut setup, 3),
        [CloseChoice::Close, CloseChoice::Cancel]
    );
}

#[gpui::test]
fn a_lost_pane_closes_without_a_question(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    setup.core.shell_waits.set(Some(Some(false)));

    close_key(&mut setup);

    // Not even asked: its session is not ended by closing it.
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
    assert_eq!(close_choice_of(&mut setup, 3), None);
    assert!(!detachable(&mut setup, 3));
}

#[gpui::test]
fn the_close_button_asks_in_the_pane_when_a_program_runs(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.shell_waits.set(Some(Some(false)));

    click_button(&mut setup, 1, HeaderButton::Close);
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::ShellWaits { pane: PaneId(1) }]);
    assert_eq!(close_choice_of(&mut setup, 1), Some(CloseChoice::Cancel));
    assert_eq!(close_choice_of(&mut setup, 2), None);
    // The answer is given in that pane: it has the keyboard.
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn the_menu_of_a_pane_in_a_session_lets_it_go(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    assert!(detachable(&mut setup, 1));
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });

    view.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::DetachRequested)
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
}

#[gpui::test]
fn a_detach_the_core_refuses_says_why_and_the_pane_stays(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    *setup.core.detach_fails.borrow_mut() = Some("not in a session".to_owned());
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });

    view.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::DetachRequested)
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("not in a session"), "{notice}");
    assert!(says_a_failure(&mut setup));
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn a_pane_closed_by_a_client_is_not_asked_about_in_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.shell_waits.set(Some(Some(false)));

    // The user has confirmed it at the gate already.
    assert_eq!(
        carry(&mut setup, Tool::ClosePane { pane: 1 }),
        Ok(Carried::Changed(Change::Closed { pane: 1 }))
    );

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(1) }]);
    assert_eq!(close_choice_of(&mut setup, 1), None);
}

#[gpui::test]
fn a_client_lets_a_pane_in_a_session_go_and_no_other(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.split_right(2);

    assert_eq!(
        carry(&mut setup, Tool::DetachPane { pane: 1 }),
        Ok(Carried::Changed(Change::Detached { pane: 1 }))
    );
    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    // The user sees that a client did this.
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains('1'), "{note}");

    // Pane 2 is in a session too, but isolated: refused like a pane that
    // is not there, and nothing is sent.
    setup.cx.dispatch_action(ToggleIsolation);
    let isolated = carry(&mut setup, Tool::DetachPane { pane: 2 });
    let missing = carry(&mut setup, Tool::DetachPane { pane: 404 });
    assert!(refused_as_unknown(&isolated), "{isolated:?}");
    assert_eq!(isolated, missing);
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_client_cannot_let_go_a_pane_without_a_session(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    let answer = carry(&mut setup, Tool::DetachPane { pane: 1 });

    assert!(
        matches!(&answer, Err(refusal) if refusal.code == RefusalCode::Invalid),
        "{answer:?}"
    );
    assert_eq!(setup.core.take(), []);
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn a_detached_pane_keeps_its_name_with_its_session(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");
    setup.core.take();

    setup.cx.dispatch_action(ClosePane);
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();
    assert!(setup
        .core
        .take()
        .contains(&Request::DetachPane { pane: PaneId(1) }));
    setup.event(Event::PaneClosed { pane: PaneId(1) });

    // The session runs on, and so does its name: it comes back with it.
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("build")
    );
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

#[gpui::test]
fn a_host_whose_profile_allows_it_writes_to_the_clipboard_and_the_window_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    host_writes(&mut setup, 3, false, "hello from the host");

    assert_eq!(
        clipboard_of(&mut setup).as_deref(),
        Some("hello from the host")
    );
    assert_eq!(primary_of(&mut setup).as_deref(), Some(MINE));
    // The user sees which host changed the clipboard, and how much it put
    // there, but not what.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(!says_a_failure(&mut setup));
    assert!(notice.contains("Build box"), "{notice}");
    assert!(notice.contains("19"), "{notice}");
    assert!(!notice.contains("hello"), "{notice}");
}

#[gpui::test]
fn a_host_that_names_the_primary_selection_writes_there_and_nowhere_else(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    host_writes(&mut setup, 3, true, "for the middle button");

    assert_eq!(
        primary_of(&mut setup).as_deref(),
        Some("for the middle button")
    );
    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("primary"), "{notice}");
    assert!(!notice.contains("middle"), "{notice}");
}

#[gpui::test]
fn a_host_whose_profile_does_not_allow_it_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, false);

    // The event should not have come; the window does not believe it.
    host_writes(&mut setup, 3, false, "hello from the host");
    host_writes(&mut setup, 3, true, "hello from the host");

    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(primary_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_pane_on_this_machine_or_one_that_is_not_there_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    host_writes(&mut setup, 1, false, "from this machine");
    host_writes(&mut setup, 9, false, "from nowhere");

    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_write_that_is_too_large_or_no_plain_text_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    let too_large = "a".repeat(mimir_term::MAX_HOST_CLIPBOARD_BYTES + 1);
    host_writes(&mut setup, 3, false, &too_large);
    host_writes(&mut setup, 3, false, "echo safe\x1b[31m");
    host_writes(&mut setup, 3, true, "rm -rf ~\x03");
    host_writes(&mut setup, 3, false, "");

    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(primary_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_write_of_the_greatest_size_is_taken(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    let largest = "a".repeat(mimir_term::MAX_HOST_CLIPBOARD_BYTES);
    host_writes(&mut setup, 3, false, &largest);

    assert_eq!(clipboard_of(&mut setup), Some(largest));
}

#[test]
fn printing_a_write_shows_nothing_of_its_text() {
    let event = Event::ClipboardWrite {
        pane: PaneId(3),
        primary: false,
        text: ClipboardText::new("hunter2".to_owned()),
    };

    let printed = format!("{event:?}");

    assert!(!printed.contains("hunter2"), "{printed}");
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

#[gpui::test]
fn ctrl_over_a_pane_asks_for_its_remote_once_and_a_click_on_a_reference_opens_the_address(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    *setup.core.remote.borrow_mut() = Some(GITLAB_REMOTE.to_owned());
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"see !243 now".to_vec(),
    });
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });
    let geometry = view
        .read_with(setup.cx, |view, _| view.geometry())
        .expect("the pane was painted");
    let on_it = geometry.cell_center(0, 5);
    setup.core.take();

    // Without Ctrl nothing is asked.
    setup
        .cx
        .simulate_mouse_move(on_it, None::<MouseButton>, Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(remote_questions(&setup.core.take()), Vec::<u64>::new());

    // Ctrl over the pane asks the core, once.
    setup
        .cx
        .simulate_mouse_move(on_it, None::<MouseButton>, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(remote_questions(&setup.core.take()), [1]);
    assert_eq!(
        view.read_with(setup.cx, |view, _| view.remote().map(str::to_owned)),
        Some(GITLAB_REMOTE.to_owned())
    );
    let shown = view.read_with(setup.cx, |view, _| view.link_target_shown());
    assert_eq!(shown.map(|shown| shown.target).as_deref(), Some(GITLAB_MR));

    // The click opens the address made from the remote; the core is not
    // asked again while the answer is fresh, and hears nothing of it.
    setup.cx.simulate_click(on_it, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(setup.cx.opened_url().as_deref(), Some(GITLAB_MR));
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_pane_without_a_remote_has_no_link_where_a_reference_stands(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"see !243 now".to_vec(),
    });
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });
    let geometry = view
        .read_with(setup.cx, |view, _| view.geometry())
        .expect("the pane was painted");
    let on_it = geometry.cell_center(0, 5);
    setup.core.take();

    setup
        .cx
        .simulate_mouse_move(on_it, None::<MouseButton>, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(remote_questions(&setup.core.take()), [1]);
    assert_eq!(
        view.read_with(setup.cx, |view, _| view.link_target_shown()),
        None
    );
    setup.cx.simulate_click(on_it, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(setup.cx.opened_url(), None);
}

#[gpui::test]
fn the_panel_asks_for_the_remote_of_its_pane_where_an_answer_names_a_reference(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    *setup.core.remote.borrow_mut() = Some(GITLAB_REMOTE.to_owned());
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    // An answer without a reference needs no remote.
    assert_eq!(remote_questions(&setup.core.take()), Vec::<u64>::new());

    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(200, "Opened !243 for #17."));
    a_while(&mut setup);
    assert_eq!(remote_questions(&setup.core.take()), [1]);
    let panel = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_panel().clone());
    assert_eq!(
        panel.read_with(setup.cx, |panel, _| panel.links()),
        [GITLAB_MR, GITLAB_ISSUE]
    );

    // A newer answer asks nothing while the remote is fresh.
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(300, "Opened !243 for #17 and #18."));
    a_while(&mut setup);
    assert_eq!(remote_questions(&setup.core.take()), Vec::<u64>::new());
    assert_eq!(panel.read_with(setup.cx, |panel, _| panel.links()).len(), 3);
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

#[gpui::test]
fn a_session_on_this_machine_without_a_pane_stands_under_it_from_the_start(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_a_local_session(cx);

    // Asked when the window starts.
    assert!(setup.core.here_questions.get() >= 1);
    // The session a pane shows is not one without a pane.
    assert_eq!(here_without_pane(&mut setup), ["pane-2"]);
    // A session that is not of Mimir's making is never listed, whatever
    // the core says.
    *setup.core.here.borrow_mut() = vec!["work".to_owned(), "pane-02".to_owned()];
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert!(here_without_pane(&mut setup).is_empty());
}

#[gpui::test]
fn choosing_a_session_on_this_machine_opens_a_pane_for_it_once(cx: &mut TestAppContext) {
    let mut setup = open_with_a_local_session(cx);
    setup.core.take();
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: String::new(),
        session: "pane-2".to_owned(),
    };

    // A held Enter asks more than once.
    choose_in_sidebar(&mut setup, chosen.clone());
    choose_in_sidebar(&mut setup, chosen);

    assert_eq!(
        setup.core.take(),
        [Request::OpenPane {
            command: None,
            directory: None,
            session: Some("pane-2".to_owned()),
            columns: 80,
            rows: 24,
        }]
    );
    setup.announce(2);
    // It has a pane now and is no longer listed as without one.
    assert!(here_without_pane(&mut setup).is_empty());
    assert!(sidebar_of(&mut setup).0.iter().any(|(pane, _)| *pane == 2));
}

#[gpui::test]
fn ending_a_session_on_this_machine_asks_the_core_and_looks_again(cx: &mut TestAppContext) {
    let mut setup = open_with_a_local_session(cx);
    setup.core.take();
    let asked_before = setup.core.here_questions.get();
    // The core ends it: afterwards this machine has one session less.
    *setup.core.here.borrow_mut() = vec!["pane-1".to_owned()];

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: String::new(),
            session: "pane-2".to_owned(),
        },
    );

    assert_eq!(
        setup.core.take(),
        [Request::EndSession {
            session: "pane-2".to_owned(),
        }]
    );
    assert!(setup.core.here_questions.get() > asked_before);
    assert!(here_without_pane(&mut setup).is_empty());
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_session_on_this_machine_that_could_not_be_ended_stays_listed_and_the_user_is_told_why(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_a_local_session(cx);
    *setup.core.ending_fails.borrow_mut() = Some("tmux did not answer in time".to_owned());

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: String::new(),
            session: "pane-2".to_owned(),
        },
    );

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("tmux did not answer"), "{notice}");
    assert_eq!(here_without_pane(&mut setup), ["pane-2"]);
}

#[gpui::test]
fn detaching_a_pane_on_this_machine_lists_its_session_as_one_without_a_pane(
    cx: &mut TestAppContext,
) {
    let mut setup = open_in_session(cx);
    assert!(here_without_pane(&mut setup).is_empty());
    let asked_before = setup.core.here_questions.get();
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();
    // The core lets the pane go; its session runs on without one.
    *setup.core.here.borrow_mut() = vec!["pane-1".to_owned()];

    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();
    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert!(setup.core.here_questions.get() > asked_before);
    assert_eq!(here_without_pane(&mut setup), ["pane-1"]);
}

#[gpui::test]
fn a_pane_on_this_machine_without_a_session_asks_nothing_about_sessions_when_it_goes(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let asked_before = setup.core.here_questions.get();

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.core.here_questions.get(), asked_before);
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

#[gpui::test]
fn a_click_on_the_name_in_the_header_names_the_pane_and_keeps_the_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    setup.core.take();

    // The name of pane 1 stands at the left of its header.
    let spot = name_spot(&mut setup, 1);
    let header = setup.header_bounds(1);
    assert!(header.contains(&spot.center()), "{spot:?} in {header:?}");

    setup.press(spot.center());
    // Nothing opens while the button is down: it may become a drag.
    assert_eq!(naming_of(&mut setup), None);
    setup.release(spot.center());
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    assert_eq!(setup.active(), Some(PaneId(1)));
    // The field has the keyboard.
    setup.cx.simulate_input("deploy");
    setup.cx.simulate_keystrokes("enter");

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("deploy"));
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("deploy")
    );
    assert!(
        !setup
            .core
            .take()
            .iter()
            .any(|request| matches!(request, Request::Input { .. })),
        "the name is no input"
    );
}

#[gpui::test]
fn a_drag_that_starts_on_the_name_moves_the_pane_and_opens_no_field(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let spot = name_spot(&mut setup, 1);
    let zone = setup.zone(3, Edge::Right);

    setup.press(spot.center());
    setup.drag_to(zone);
    setup.release(zone);

    assert_eq!(naming_of(&mut setup), None);
    assert_eq!(setup.shape(), "[2 3 1]");
}

#[gpui::test]
fn a_double_click_beside_the_name_still_zooms(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header_bounds(1);
    // Far right of the name, left of the buttons.
    let beside = point(header.center().x, header.center().y);
    setup.cx.simulate_event(MouseDownEvent {
        position: beside,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    setup.release(beside);
    let zoomed = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.zoomed_pane());
    assert_eq!(zoomed, Some(PaneId(1)));
    assert_eq!(naming_of(&mut setup), None);
}

#[gpui::test]
fn the_rename_key_works_while_the_terminal_has_the_keyboard_and_the_name_is_kept(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });
    setup
        .cx
        .update(|window, cx| gpui::Focusable::focus_handle(view.read(cx), cx).focus(window, cx));
    setup.cx.simulate_keystrokes("x");
    assert!(
        setup.core.take().contains(&input(1, b"x")),
        "the terminal has the keys"
    );

    setup.cx.simulate_keystrokes("ctrl-shift-r");
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    setup.cx.simulate_input("logs");
    setup.cx.simulate_keystrokes("enter");

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("logs"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "logs".to_owned())]);
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("logs")
    );
    assert!(!setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::Input { bytes, .. } if bytes != b"x")));
}

// Two panes never look alike.

#[gpui::test]
fn two_shells_in_the_same_directory_are_told_apart(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(1, Some("bash"), Some("~")),
        in_front(2, Some("bash"), Some("~")),
    ];
    a_branch_round(&mut setup);
    // Same directory, same host, no session: the number.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · ~ #1"));
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("bash · ~ #2"));
    assert_eq!(
        sidebar_of(&mut setup).0,
        [(1, "bash · ~ #1".to_owned()), (2, "bash · ~ #2".to_owned())]
    );

    // Directories that end alike: more of them.
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(1, Some("bash"), Some("~/one/app")),
        in_front(2, Some("bash"), Some("~/two/app")),
    ];
    a_branch_round(&mut setup);
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · one/app"));
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("bash · two/app"));

    // A name the user gave stays as it was written; where it is the same
    // as the other pane's line, both get their number.
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(1, Some("bash"), Some("~")),
        in_front(2, Some("bash"), Some("~")),
    ];
    a_branch_round(&mut setup);
    name_active_pane(&mut setup, "bash · ~");
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("bash · ~ #2"));
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · ~ #1"));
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

#[gpui::test]
fn an_agent_with_subagents_in_a_tmux_session_has_its_tags_and_a_plain_shell_none(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    *setup.core.states.borrow_mut() = vec![PaneAgent {
        subagents: 3,
        ..pane_agent(1, AgentKind::ClaudeCode, AgentState::Working)
    }];
    a_round(&mut setup);

    // The subagents are a number alone, no word beside it (owner's
    // decision D10, 22 December 2026: "ich brauch nur eine Zahl kein Wort").
    assert_eq!(row_tags(&mut setup, 1), ["CC · working", "3", "tx"]);
    assert_eq!(header_words(&mut setup, 1)[1], "3");
    // The header shows the same tags; a pane of this machine names no
    // host there.
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_some());
    assert!(setup.cx.debug_bounds("pane-tag-1-2").is_some());
    assert!(setup.cx.debug_bounds("pane-tag-1-3").is_none());

    // Waiting for its own subagents is work: no lamp, never "waits".
    *setup.core.states.borrow_mut() = vec![PaneAgent {
        subagents: 2,
        waits_for: Some(mimir_proto::WaitsFor::Subagents),
        ..pane_agent(1, AgentKind::ClaudeCode, AgentState::Working)
    }];
    a_round(&mut setup);
    let tags = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0].directories[0].rows[0]
            .tags
            .clone()
    });
    assert_eq!(tags[0].text, "CC · subagents");
    assert_eq!(tags[0].look, mimir_ui::tags::TagLook::Quiet);

    // An agent that waits for the user lights the one tag with a fill.
    *setup.core.states.borrow_mut() = vec![pane_agent(1, AgentKind::OpenCode, AgentState::Waiting)];
    a_round(&mut setup);
    let tags = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0].directories[0].rows[0]
            .tags
            .clone()
    });
    assert_eq!(tags[0].text, "OC · waits");
    assert_eq!(tags[0].look, mimir_ui::tags::TagLook::Waits);
}

#[gpui::test]
fn a_plain_shell_without_a_session_has_no_tags(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    assert!(row_tags(&mut setup, 1).is_empty());
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_none());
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

#[gpui::test]
fn the_header_shows_the_load_of_the_host_quietly_and_warns_above_the_threshold(
    cx: &mut TestAppContext,
) {
    use mimir_ui::tags::TagLook::{Quiet, Strained};
    /// The tags of pane 1 after the core said this of its host.
    fn told(setup: &mut Setup, load: PaneLoad) -> Vec<(String, mimir_ui::tags::TagLook)> {
        *setup.core.loads.borrow_mut() = vec![load];
        a_branch_round(setup);
        header_tags_of(setup, 1)
    }
    let mut setup = open(cx);
    // Nothing known: no tag.
    a_branch_round(&mut setup);
    assert!(header_tags_of(&mut setup, 1).is_empty());
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_none());

    // A quiet tag with the load on the processors and the memory in use,
    // drawn in the header and not in the row of the sidebar.
    assert_eq!(
        told(&mut setup, loaded(1, 243, 4, 52)),
        [("load 2.4/4 · RAM 52%".to_owned(), Quiet)]
    );
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_some());
    assert!(row_tags(&mut setup, 1).is_empty());

    // Exactly at the threshold it stays quiet.
    assert_eq!(
        told(&mut setup, loaded(1, 400, 4, 90)),
        [("load 4.0/4 · RAM 90%".to_owned(), Quiet)]
    );
    // Above it, for the processors or for the memory, it warns.
    assert_eq!(
        told(&mut setup, loaded(1, 410, 4, 10)),
        [("load 4.1/4 · RAM 10%".to_owned(), Strained)]
    );
    assert_eq!(
        told(&mut setup, loaded(1, 10, 4, 91)),
        [("load 0.1/4 · RAM 91%".to_owned(), Strained)]
    );
    // From 10 on the load is a whole number, rounded.
    assert_eq!(
        told(&mut setup, loaded(1, 1250, 16, 30)),
        [("load 13/16 · RAM 30%".to_owned(), Quiet)]
    );
    assert_eq!(
        told(&mut setup, loaded(1, 995, 8, 30)),
        [("load 10/8 · RAM 30%".to_owned(), Strained)]
    );

    // What the host does not say is missing.
    let memory_only = PaneLoad {
        pane: PaneId(1),
        load: mimir_proto::HostLoad {
            cpu: None,
            memory_percent: Some(40),
        },
    };
    assert_eq!(
        told(&mut setup, memory_only),
        [("RAM 40%".to_owned(), Quiet)]
    );
    let cpu_only = PaneLoad {
        pane: PaneId(1),
        load: mimir_proto::HostLoad {
            cpu: Some(mimir_proto::CpuLoad {
                hundredths: 250,
                cpus: 2,
            }),
            memory_percent: None,
        },
    };
    assert_eq!(
        told(&mut setup, cpu_only),
        [("load 2.5/2".to_owned(), Strained)]
    );
    // Numbers no host can have are not shown, whoever sent them.
    assert!(told(&mut setup, loaded(1, 100, 0, 101)).is_empty());
    assert_eq!(
        told(&mut setup, loaded(1, 100, 0, 50)),
        [("RAM 50%".to_owned(), Quiet)]
    );

    // A pane the window does not have shows nothing, and when the core no
    // longer says it, the tag is gone.
    assert!(told(&mut setup, loaded(9, 100, 4, 50)).is_empty());
    assert_eq!(told(&mut setup, loaded(1, 100, 4, 50)).len(), 1);
    *setup.core.loads.borrow_mut() = Vec::new();
    a_branch_round(&mut setup);
    assert!(header_tags_of(&mut setup, 1).is_empty());
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_none());
}

/// Draws the window twice, so that what a header shows was counted with
/// the size of this frame.
fn redraw(setup: &mut Setup) {
    for _ in 0..2 {
        setup.cx.update(|window, _| window.refresh());
        setup.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_load_gives_way_first_in_a_narrow_header_at_text_sizes_12_and_20(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    *setup.core.loads.borrow_mut() = vec![loaded(1, 243, 4, 52)];
    a_branch_round(&mut setup);
    let wanted = ["tx".to_owned(), "load 2.4/4 · RAM 52%".to_owned()];
    let chips = ["pane-tag-1-0", "pane-tag-1-1", "pane-tag-1-2"];
    let buttons = [
        HeaderButton::AgentPanel,
        HeaderButton::SplitRight,
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ];

    for pixels in [12, 20] {
        let text = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.set_text_size(text, window, cx)
            });
        let mut tmux_alone = false;
        for width in (200..=1800).rev().step_by(20) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            let shown: Vec<String> = header_tags_of(&mut setup, 1)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
            // Whole tags from the front: the load is never shown without
            // the tag before it.
            assert!(
                wanted.starts_with(&shown),
                "{shown:?} at {width} px, text size {pixels}"
            );
            if width == 1800 {
                assert_eq!(shown, wanted, "text size {pixels}");
            }
            tmux_alone |= shown == wanted[..1];

            // Drawn as counted: inside the header, after the name and
            // before every button that is there.
            let header = setup.header_bounds(1);
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(1))
            });
            let placed: Vec<Bounds<Pixels>> = buttons
                .iter()
                .filter_map(|button| {
                    setup.workspace.read_with(setup.cx, |workspace, _| {
                        workspace.header_button_bounds(PaneId(1), *button)
                    })
                })
                .collect();
            for (place, chip) in chips.iter().enumerate() {
                let drawn = setup.cx.debug_bounds(chip);
                assert_eq!(
                    drawn.is_some(),
                    place < shown.len(),
                    "{chip} at {width} px, text size {pixels}"
                );
                let Some(drawn) = drawn else {
                    continue;
                };
                let at = format!("{chip} at {width} px, text size {pixels}");
                assert!(drawn.left() >= header.left() - px(0.5), "{at}");
                assert!(drawn.right() <= header.right() + px(0.5), "{at}");
                assert!(drawn.top() >= header.top() - px(0.5), "{at}");
                assert!(drawn.bottom() <= header.bottom() + px(0.5), "{at}");
                if let Some(name) = name {
                    assert!(drawn.left() >= name.right() - px(1.), "{at}: over the name");
                }
                for button in &placed {
                    assert!(
                        drawn.right() <= button.left() + px(1.),
                        "{at}: over a button"
                    );
                }
            }
        }
        assert!(
            tmux_alone,
            "at text size {pixels} some header had room for tx and not for the load"
        );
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

#[gpui::test]
fn folders_are_made_named_and_filled_from_the_sidebar(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    setup.split_right(3);

    // "+ Folder", a name, Enter.
    let new = setup
        .cx
        .debug_bounds("sidebar-new-folder")
        .expect("the way to a new folder is shown");
    setup.cx.simulate_click(new.center(), Modifiers::none());
    setup.cx.simulate_input("mimir");
    setup.cx.simulate_keystrokes("enter");
    assert_eq!(folders_of(&mut setup), ["mimir"]);
    // An empty name makes nothing.
    setup.cx.simulate_click(new.center(), Modifiers::none());
    setup.cx.simulate_keystrokes("enter");
    assert_eq!(folders_of(&mut setup), ["mimir"]);

    let mimir = folder_id(&mut setup, "mimir");
    from_sidebar(
        &mut setup,
        SidebarEvent::PaneFolderRequested {
            pane: PaneId(3),
            folder: Some(mimir.clone()),
        },
    );
    assert_eq!(shown_folders(&mut setup), [("mimir".to_owned(), vec![3])]);
    // The pane is no longer under its host.
    assert_eq!(
        sidebar_of(&mut setup)
            .0
            .iter()
            .map(|(pane, _)| *pane)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    // The digits run through the list as it shows it: pane 3 is first.
    setup.cx.simulate_keystrokes("alt-1");
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.cx.simulate_keystrokes("alt-2");
    assert_eq!(setup.active(), Some(PaneId(1)));

    // Renamed, and taken out again.
    from_sidebar(
        &mut setup,
        SidebarEvent::FolderRenameRequested {
            folder: mimir.clone(),
            name: "  proj  ".into(),
        },
    );
    assert_eq!(folders_of(&mut setup), ["proj"]);
    from_sidebar(
        &mut setup,
        SidebarEvent::PaneFolderRequested {
            pane: PaneId(3),
            folder: None,
        },
    );
    assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![])]);
    assert_eq!(sidebar_of(&mut setup).0.len(), 3);
}

#[gpui::test]
fn folders_are_reordered_and_removing_one_leaves_every_pane_open(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let (a, b) = setup.workspace.update(setup.cx, |workspace, cx| {
        (
            workspace
                .create_folder("a", Some(PaneId(1)), cx)
                .expect("made"),
            workspace
                .create_folder("b", Some(PaneId(2)), cx)
                .expect("made"),
        )
    });
    assert_eq!(folders_of(&mut setup), ["a", "b"]);

    from_sidebar(
        &mut setup,
        SidebarEvent::FolderMoveRequested {
            folder: b.clone(),
            up: true,
        },
    );
    assert_eq!(folders_of(&mut setup), ["b", "a"]);
    // The digits follow: pane 2 in "b" is first now.
    setup.cx.simulate_keystrokes("alt-1");
    assert_eq!(setup.active(), Some(PaneId(2)));

    setup.core.take();
    from_sidebar(
        &mut setup,
        SidebarEvent::FolderRemoveRequested { folder: b },
    );
    from_sidebar(
        &mut setup,
        SidebarEvent::FolderRemoveRequested { folder: a },
    );
    assert!(folders_of(&mut setup).is_empty());
    // Both panes are open, under their host, and nothing was closed.
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(sidebar_of(&mut setup).0.len(), 2);
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::ClosePane { .. } | Request::EndSession { .. }
    )));
}

#[gpui::test]
fn folders_and_their_panes_come_back_after_a_restart(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    {
        let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
        setup.announce(1);
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.create_folder("empty one", None, cx);
            workspace.create_folder("mimir", Some(PaneId(1)), cx);
        });
        let mimir = folder_id(&mut setup, "mimir");
        let empty = folder_id(&mut setup, "empty one");
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.move_folder(&mimir, true, cx);
        });
        assert_eq!(folders_of(&mut setup), ["mimir", "empty one"]);
        let _ = empty;
    }

    let mut setup = open_with_folders(
        cx,
        FirstPanes::Sessions(vec!["pane-1".to_owned()]),
        directory.path(),
    );
    setup.announce(1);

    assert_eq!(folders_of(&mut setup), ["mimir", "empty one"]);
    assert_eq!(
        shown_folders(&mut setup),
        [
            ("mimir".to_owned(), vec![1]),
            ("empty one".to_owned(), vec![])
        ]
    );
}

#[gpui::test]
fn a_client_lists_no_isolated_pane_in_a_folder_and_cannot_move_one(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let folder = setup.workspace.update(setup.cx, |workspace, cx| {
        let folder = workspace
            .create_folder("mimir", Some(PaneId(1)), cx)
            .expect("made");
        workspace.put_in_folder(PaneId(2), Some(folder.clone()), cx);
        folder
    });
    // Pane 2 has the keyboard: it is isolated.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);

    match carry(&mut setup, Tool::ListFolders {}) {
        Ok(Carried::Folders(folders)) => {
            assert_eq!(folders.len(), 1);
            assert_eq!(folders[0].folder, folder);
            assert_eq!(folders[0].name, "mimir");
            assert_eq!(folders[0].panes, [1]);
        }
        other => panic!("{other:?}"),
    }
    // Moving the isolated pane is refused as for a pane that is not there.
    let isolated_one = carry(
        &mut setup,
        Tool::MoveToFolder {
            pane: 2,
            folder: None,
        },
    );
    let missing = carry(
        &mut setup,
        Tool::MoveToFolder {
            pane: 404,
            folder: None,
        },
    );
    assert!(refused_as_unknown(&isolated_one));
    assert_eq!(isolated_one, missing);
    // It is still in its folder.
    let still = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_folder(PaneId(2)).map(str::to_owned)
    });
    assert_eq!(still, Some(folder.clone()));

    // A pane a client may reach goes out and in; removing the folder by a
    // client closes nothing.
    assert_eq!(
        carry(
            &mut setup,
            Tool::MoveToFolder {
                pane: 1,
                folder: None
            }
        ),
        Ok(Carried::Changed(Change::TakenOutOfFolder { pane: 1 }))
    );
    setup.core.take();
    let removed = carry(
        &mut setup,
        Tool::RemoveFolder {
            folder: folder.clone(),
        },
    );
    assert_eq!(
        removed,
        Ok(Carried::Changed(Change::FolderRemoved { folder }))
    );
    assert_eq!(setup.shape(), "[1 2]");
    assert!(!setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::ClosePane { .. })));
    // A folder made by a client returns its id; an empty name makes none.
    match carry(&mut setup, Tool::CreateFolder { name: "ops".into() }) {
        Ok(Carried::FolderCreated { folder }) => {
            assert_eq!(folder_id(&mut setup, "ops"), folder)
        }
        other => panic!("{other:?}"),
    }
    assert!(carry(
        &mut setup,
        Tool::CreateFolder {
            name: String::new()
        }
    )
    .is_err());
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

#[gpui::test]
fn the_overview_is_shown_for_a_client_and_the_keyboard_stays_where_it_is(cx: &mut TestAppContext) {
    use mimir_ui::overview_page::OverviewView;
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() = vec![waiting_in(1, Some("/home/u/a"))];
    a_round(&mut setup);

    assert_eq!(
        carry(&mut setup, Tool::ShowTerminalOverview {}),
        Ok(Carried::Changed(Change::TerminalOverviewShown {}))
    );

    // The page is there, in the view asked for, with a row for each pane;
    // the keyboard is not in it, and the pane that had it is the active
    // one still.
    assert_eq!(overview_view(&mut setup), Some(OverviewView::Terminals));
    assert!(setup.cx.debug_bounds("overview-page").is_some());
    assert!(setup.cx.debug_bounds("overview-row-1").is_some());
    assert!(setup.cx.debug_bounds("overview-row-2").is_some());
    assert!(!overview_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));

    // The other tool changes the view, and nothing else.
    assert_eq!(
        carry(&mut setup, Tool::ShowAgentOverview {}),
        Ok(Carried::Changed(Change::AgentOverviewShown {}))
    );
    assert_eq!(overview_view(&mut setup), Some(OverviewView::Agents));
    assert!(!overview_has_keyboard(&mut setup));
    let agents = overview_page(&mut setup)
        .expect("shown")
        .read_with(setup.cx, |page, _| page.rows().agents.len());
    assert_eq!(agents, 1);

    // Escape takes the user back to the panes, as from any page.
    setup.cx.simulate_keystrokes("escape");
    assert!(overview_page(&mut setup).is_none());
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn the_overview_shown_for_a_client_leaves_a_page_where_it_is(cx: &mut TestAppContext) {
    use mimir_ui::overview_page::OverviewView;
    let mut setup = open_two(cx);
    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::ShowAgentOverview {}),
        Ok(Carried::Changed(Change::AgentOverviewShown {}))
    );

    // The page stays, with the keyboard; the overview waits behind it.
    assert!(settings_shown(&mut setup));
    assert!(overview_page(&mut setup).is_none());

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert_eq!(overview_view(&mut setup), Some(OverviewView::Agents));
    assert!(!overview_has_keyboard(&mut setup));
}

#[gpui::test]
fn the_overview_from_the_sidebar_has_the_keyboard_and_a_row_leads_to_its_pane(
    cx: &mut TestAppContext,
) {
    use mimir_ui::overview_page::OverviewPageEvent;
    let mut setup = open_two(cx);
    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 1 }),
        Ok(Carried::Changed(Change::Minimized { pane: 1 }))
    );
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert!(overview_page(&mut setup).is_some());
    assert!(overview_has_keyboard(&mut setup));
    // The minimised pane is listed, and says so.
    let marks = overview_page(&mut setup)
        .expect("shown")
        .read_with(setup.cx, |page, _| {
            page.rows()
                .terminals
                .iter()
                .find(|row| row.pane == PaneId(1))
                .map(|row| row.marks.clone())
        });
    assert_eq!(
        marks,
        Some(vec![mimir_ui::overview_page::PaneMark::Minimized])
    );

    let page = overview_page(&mut setup).expect("shown");
    page.update(setup.cx, |_, cx| {
        cx.emit(OverviewPageEvent::Chosen(PaneId(1)))
    });
    setup.cx.run_until_parked();

    // The pane is back and has the keyboard; the page is gone.
    assert!(overview_page(&mut setup).is_none());
    assert_eq!(minimised(&mut setup), Vec::<u64>::new());
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
}

#[gpui::test]
fn an_isolated_pane_is_listed_in_the_overview_and_marked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);

    let marks = overview_page(&mut setup)
        .expect("shown")
        .read_with(setup.cx, |page, _| {
            page.rows()
                .terminals
                .iter()
                .map(|row| (row.pane.0, row.marks.clone()))
                .collect::<Vec<_>>()
        });
    assert_eq!(
        marks,
        [
            (1, Vec::new()),
            (2, vec![mimir_ui::overview_page::PaneMark::Isolated])
        ]
    );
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
        permissions_before: None,
        permissions_after: None,
        recording: None,
        recording_impossible: false,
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

#[gpui::test]
fn claude_code_on_a_host_without_mimirs_hooks_is_offered_them_once_in_its_pane(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    *setup.core.host_plan.borrow_mut() = Some(build_box_plan());
    connect_to(&mut setup, build_box());

    // The core read the file on the host once, and found Claude Code.
    assert_eq!(setup.core.host_files_asked.get(), 1);
    assert_eq!(
        hooks_offer_of(&mut setup),
        Some((build_box().id, PaneId(3)))
    );
    // A line in the pane: under its header, above its terminal.
    assert!(painted(&mut setup, "hooks-offer-3"));
    let line = setup.cx.debug_bounds("hooks-offer-3").unwrap();
    let header = setup.header_bounds(3);
    let grid = setup.grid(3);
    assert!(
        line.top() >= header.bottom() - px(1.),
        "{line:?} {header:?}"
    );
    assert!(line.bottom() <= grid.top() + px(1.), "{line:?} {grid:?}");
    // Nothing is planned or written by the offer itself.
    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::PlanHostHooks { .. })),
        "{asked:?}"
    );

    // "Set up" leads to the page Hooks with the core's plan.
    press(&mut setup, "hooks-offer-set-up");
    assert!(hooks_offer_of(&mut setup).is_none());
    let asked = setup.core.take();
    assert!(
        asked.contains(&Request::PlanHostHooks {
            profile: build_box().id,
            change: HostHooksChange::SetUp,
        }),
        "{asked:?}"
    );
    assert_eq!(asked_to_apply(&asked), Vec::<String>::new());

    // A second pane on the same host in the same run: no second offer.
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(4);
    assert!(hooks_offer_of(&mut setup).is_none());
}

#[gpui::test]
fn the_setup_shows_the_plan_and_writes_nothing_before_the_yes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    *setup.core.host_plan.borrow_mut() = Some(build_box_plan());
    connect_to(&mut setup, build_box());
    press(&mut setup, "hooks-offer-set-up");

    // The page shows the host with exactly the plan of the core.
    let views = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.host_hooks_views());
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].label, "Build box");
    assert_eq!(views[0].plan, Some(build_box_plan()));
    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .hooks_page()
            .map(|page| page.read(cx).hosts().to_vec())
    });
    assert_eq!(shown, Some(views));
    assert!(painted(&mut setup, "hooks-host-0-plan"));
    assert!(painted(&mut setup, "hooks-host-0-plan-path"));
    assert!(painted(&mut setup, "hooks-host-0-plan-socket"));
    assert_eq!(asked_to_apply(&setup.core.take()), Vec::<String>::new());

    // Cancel: the plan goes, and nothing is written.
    press(&mut setup, "hooks-host-0-cancel");
    assert!(!painted(&mut setup, "hooks-host-0-plan"));
    assert_eq!(asked_to_apply(&setup.core.take()), Vec::<String>::new());

    // Set up again, and the yes: exactly that plan, once.
    press(&mut setup, "hooks-host-0-set-up");
    assert!(painted(&mut setup, "hooks-host-0-confirm"));
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
    press(&mut setup, "hooks-host-0-confirm");
    let asked = setup.core.take();
    assert_eq!(asked_to_apply(&asked), ["plan-of-the-core"]);
    // The switch and the file are read again, never assumed.
    assert!(asked.contains(&Request::ListProfiles {}), "{asked:?}");
    assert!(painted(&mut setup, "hooks-host-0-note"));
    assert!(!painted(&mut setup, "hooks-host-0-confirm"));
}

#[gpui::test]
fn a_host_whose_user_declined_or_whose_hooks_are_on_is_not_offered_them(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    let declined = SshProfile {
        hooks_declined: true,
        ..build_box()
    };
    connect_to(&mut setup, declined);
    // Not even asked whether Claude Code is there.
    assert_eq!(setup.core.host_files_asked.get(), 0);
    assert!(hooks_offer_of(&mut setup).is_none());
    // Claude Code in the pane does not bring it either.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(3, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    assert!(hooks_offer_of(&mut setup).is_none());
    assert!(!painted(&mut setup, "hooks-offer-3"));
}

#[gpui::test]
fn a_host_with_its_hooks_switched_on_is_not_offered_them(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    let on = SshProfile {
        hooks: true,
        ..build_box()
    };
    connect_to(&mut setup, on);
    assert_eq!(setup.core.host_files_asked.get(), 0);
    assert!(hooks_offer_of(&mut setup).is_none());
}

#[gpui::test]
fn claude_code_found_in_a_pane_brings_the_offer_and_not_for_this_host_is_kept(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    // The core cannot read the file: the agent in the pane tells.
    connect_to(&mut setup, build_box());
    assert!(hooks_offer_of(&mut setup).is_none());
    *setup.core.states.borrow_mut() =
        vec![pane_agent(3, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    assert_eq!(
        hooks_offer_of(&mut setup),
        Some((build_box().id, PaneId(3)))
    );
    setup.core.take();

    // "Not for this host": kept in the profile by the core.
    press(&mut setup, "hooks-offer-decline");
    assert!(hooks_offer_of(&mut setup).is_none());
    let saved: Vec<SshProfile> = setup
        .core
        .take()
        .into_iter()
        .filter_map(|request| match request {
            Request::SaveProfile { profile } => Some(*profile),
            _ => None,
        })
        .collect();
    assert_eq!(
        saved,
        [SshProfile {
            hooks_declined: true,
            ..build_box()
        }]
    );
    // Not again in this run, whatever the agents do.
    a_round(&mut setup);
    assert!(hooks_offer_of(&mut setup).is_none());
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

#[gpui::test]
fn the_sidebar_and_the_overview_say_at_each_host_whether_its_hooks_are_on(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
    connect_to(
        &mut setup,
        SshProfile {
            hooks: true,
            ..build_box()
        },
    );
    let host = build_box().label();
    assert_eq!(sidebar_host_hooks(&mut setup, &host), Some(HooksTag::On));
    // This machine is no SSH host: its heading says nothing about hooks.
    assert_eq!(sidebar_host_hooks(&mut setup, "pi5"), None);
    let tagged = (0..8).any(|line| {
        let name: &'static str = Box::leak(format!("sidebar-host-hooks-{line}").into_boxed_str());
        painted(&mut setup, name)
    });
    assert!(tagged, "the heading of the host wears the tag");

    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert_eq!(
        overview_host_hooks(&mut setup),
        Some(vec![(host.clone(), HooksTag::On)])
    );
    assert!(painted(&mut setup, "overview-host-hooks-0"));

    // The forwarding fails: the next answer of the core says so, and both
    // say it, never what was true before. The switch is still on: not
    // "Hooks off", but on without events.
    *setup.core.host_hooks.borrow_mut() = vec![HostHooks {
        active: false,
        forward: HostHooksForward::Failed {
            problem: mimir_proto::HostHooksProblem::ForwardRefused,
        },
        ..build_box_hooks(true, true)
    }];
    a_round(&mut setup);
    assert_eq!(
        sidebar_host_hooks(&mut setup, &host),
        Some(HooksTag::OnWithoutEvents)
    );
    assert_eq!(
        overview_host_hooks(&mut setup),
        Some(vec![(host.clone(), HooksTag::OnWithoutEvents)])
    );
    // The switch goes off: off.
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    a_round(&mut setup);
    assert_eq!(sidebar_host_hooks(&mut setup, &host), Some(HooksTag::Off));
    assert_eq!(
        overview_host_hooks(&mut setup),
        Some(vec![(host.clone(), HooksTag::Off)])
    );

    // The core cannot say: nothing is left standing.
    setup.core.host_hooks.borrow_mut().clear();
    a_round(&mut setup);
    assert_eq!(sidebar_host_hooks(&mut setup, &host), None);
    assert_eq!(overview_host_hooks(&mut setup), Some(Vec::new()));
}

/// The hooks of this machine are what the core says this machine can do:
/// asked, not assumed (`Capabilities.hooks`).
#[gpui::test]
fn this_machine_says_whether_its_hooks_reach_mimir_as_the_core_tells(cx: &mut TestAppContext) {
    for told in [true, false] {
        let mut setup = open_two(cx);
        setup
            .workspace
            .update(setup.cx, |workspace, cx| workspace.set_host("pi5", cx));
        setup.core.local_hooks.set(Some(told));
        *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
        connect_to(
            &mut setup,
            SshProfile {
                hooks: true,
                ..build_box()
            },
        );
        let tag = if told { HooksTag::On } else { HooksTag::Off };
        assert_eq!(sidebar_host_hooks(&mut setup, "pi5"), Some(tag));
    }
}

/// A profile whose switch for hooks is on has its section on the page
/// Hooks before it is connected in this run: the page says that it is not
/// connected, and offers nothing to write.
#[gpui::test]
fn a_profile_with_its_hooks_switched_on_is_on_the_page_before_it_connects(cx: &mut TestAppContext) {
    let setup = open_two(cx);
    setup.core.profiles.borrow_mut().extend([
        SshProfile {
            hooks: true,
            ..build_box()
        },
        staging(),
    ]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();

    let views = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.host_hooks_views());
    assert_eq!(views.len(), 1, "only the profile whose switch is on");
    assert_eq!(views[0].label, "Build box");
    assert!(views[0].hooks.switched_on);
    assert!(!views[0].hooks.connected);
    assert!(!views[0].hooks.active);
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

#[gpui::test]
fn a_pane_dragged_onto_a_folder_in_the_sidebar_is_kept_there_after_a_restart(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    {
        let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
        setup.announce(1);
        setup.split_right(2);
        let proj = setup
            .workspace
            .update(setup.cx, |workspace, cx| {
                workspace.create_folder("proj", None, cx)
            })
            .expect("made");
        setup.cx.run_until_parked();

        let from = pane_line(&mut setup, 1).center();
        let to = folder_line(&mut setup, &proj).center();
        drag_row(&mut setup, from, to);
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);
        let still = setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_folder(PaneId(1)).map(str::to_owned)
        });
        assert_eq!(still, Some(proj.clone()));
        // It no longer stands under its host.
        assert_eq!(
            sidebar_of(&mut setup)
                .0
                .iter()
                .map(|(pane, _)| *pane)
                .collect::<Vec<_>>(),
            [2]
        );

        // A plain click on the row of the other pane gives it the keyboard
        // and moves nothing.
        let other = pane_line(&mut setup, 2).center();
        setup.cx.simulate_click(other, Modifiers::none());
        assert_eq!(setup.active(), Some(PaneId(2)));
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);

        // Out onto the host, and in once more.
        let from = pane_line(&mut setup, 1).center();
        let host = sidebar_line(&mut setup, |line| {
            matches!(line, mimir_ui::sidebar::Line::Host { .. })
        })
        .center();
        drag_row(&mut setup, from, host);
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![])]);
        let from = pane_line(&mut setup, 1).center();
        let to = folder_line(&mut setup, &proj).center();
        drag_row(&mut setup, from, to);
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);
    }

    let mut setup = open_with_folders(
        cx,
        FirstPanes::Sessions(vec!["pane-1".to_owned()]),
        directory.path(),
    );
    setup.announce(1);
    assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);
}

#[gpui::test]
fn a_folder_dragged_in_the_sidebar_takes_its_new_place_and_keeps_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    let (a, _b, c) = setup.workspace.update(setup.cx, |workspace, cx| {
        (
            workspace.create_folder("a", None, cx).expect("made"),
            workspace.create_folder("b", None, cx).expect("made"),
            workspace.create_folder("c", None, cx).expect("made"),
        )
    });
    setup.cx.run_until_parked();

    // "a" by the end of its heading, down to the lower half of "c".
    let heading = folder_line(&mut setup, &a);
    let from = point(heading.right() - px(12.), heading.center().y);
    let to = point(from.x, folder_line(&mut setup, &c).bottom() - px(2.));
    drag_row(&mut setup, from, to);

    assert_eq!(folders_of(&mut setup), ["b", "c", "a"]);
    let kept = mimir_ui::pane_folders::PaneFolders::new(
        mimir_core::store::Store::open(directory.path()).expect("the store opens"),
    )
    .folders()
    .expect("read")
    .into_iter()
    .map(|folder| folder.name)
    .collect::<Vec<_>>();
    assert_eq!(kept, ["b", "c", "a"]);

    // The place a folder is given beyond the end is the end; a folder that
    // is not there is no folder.
    setup.workspace.update(setup.cx, |workspace, cx| {
        assert!(workspace.place_folder(&c, 9, cx));
        assert!(!workspace.place_folder(&"0".repeat(32), 0, cx));
    });
    assert_eq!(folders_of(&mut setup), ["b", "a", "c"]);
}

#[gpui::test]
fn an_isolated_pane_can_be_dragged_into_a_folder_and_no_client_sees_it_there(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("mimir", Some(PaneId(1)), cx)
        })
        .expect("made");
    // Pane 2 has the keyboard: it is isolated.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    setup.cx.run_until_parked();

    let from = pane_line(&mut setup, 2).center();
    let to = folder_line(&mut setup, &folder).center();
    drag_row(&mut setup, from, to);
    let home = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_folder(PaneId(2)).map(str::to_owned)
    });
    assert_eq!(home, Some(folder.clone()));

    match carry(&mut setup, Tool::ListFolders {}) {
        Ok(Carried::Folders(folders)) => {
            assert_eq!(folders.len(), 1);
            assert_eq!(folders[0].panes, [1]);
        }
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn escape_gives_up_a_drag_in_the_sidebar_and_does_not_reach_the_pane(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("mimir", None, cx)
        })
        .expect("made");
    setup.cx.run_until_parked();
    setup.core.take();

    let from = pane_line(&mut setup, 1).center();
    let to = folder_line(&mut setup, &folder).center();
    setup.press(from);
    setup.drag_through_within_a_frame(&[point(from.x, from.y - px(8.)), to]);
    setup.cx.run_until_parked();
    let held = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).drop_target()
    });
    assert_eq!(
        held,
        Some(mimir_ui::sidebar::DropTarget::Into(folder.clone()))
    );
    setup.cx.simulate_keystrokes("escape");
    setup.release(to);
    setup.cx.run_until_parked();

    assert_eq!(shown_folders(&mut setup), [("mimir".to_owned(), vec![])]);
    // The key was the drag's: the program in the pane got no Escape.
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::Input { bytes, .. } if bytes.contains(&0x1b)
    )));
}

#[gpui::test]
fn a_session_that_has_a_name_keeps_it_when_a_client_opens_it_under_another(
    cx: &mut TestAppContext,
) {
    // Giving a session that the user named another name would be a
    // renaming, and that is asked on its own (name_pane).
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Plain, directory.path());
    setup.announce(1);
    setup.split_right(2);
    build_box_with_a_session_without_a_pane(&mut setup);
    let key = mimir_ui::pane_names::SessionKey::host(build_box().id, WITHOUT_PANE);
    pane_names_in(directory.path())
        .put(&key, "nightly")
        .expect("the name is kept");
    let tool = Tool::OpenHostSession {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
        name: Some("prod".to_owned()),
    };

    let _verdict = ask_the_user(&mut setup, 7, tool.clone());
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("“nightly”"), "{asked}");
    assert!(asked.contains("“prod”"), "{asked}");
    assert!(asked.contains("keeps that name"), "{asked}");
    setup.cx.dispatch_action(mimir_ui::workspace::RefuseAi);
    setup.cx.run_until_parked();

    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    setup.core.take();
    setup.announce(4);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    assert_eq!(name_of(&mut setup, 4).as_deref(), Some("nightly"));
    assert_eq!(
        kept_name(directory.path(), &key).as_deref(),
        Some("nightly")
    );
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

#[gpui::test]
fn a_host_whose_last_pane_goes_keeps_its_sessions_without_a_pane_while_it_is_connected(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    let asked_before = setup.core.host_questions.get();

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    // The host is asked again over the connection that stands, and its
    // group stays with both sessions: the one that had no pane and the one
    // whose pane went.
    assert!(setup.core.host_questions.get() > asked_before);
    let listed = without_pane(&mut setup);
    let host = listed
        .iter()
        .find(|(host, _)| host == "Build box")
        .expect("the host is still listed");
    assert_eq!(host.1, [SESSION_ON_HOST, WITHOUT_PANE]);
    // The way to a new pane on the host stays where it is.
    assert!(profiles_without_a_pane(&mut setup).contains(&"Build box".to_owned()));
    // Nothing went wrong.
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_session_without_a_pane_says_what_runs_in_it_and_since_when(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.about.borrow_mut() = vec![SessionOnHost {
        session: WITHOUT_PANE.to_owned(),
        program: Some("claude".to_owned()),
        // Five minutes short of four hours.
        age_seconds: Some(4 * 3_600 - 300),
        directory: None,
        attached: false,
    }];
    build_box_without_a_pane(&mut setup);

    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert!(said.contains("claude"), "{said}");
    assert!(said.contains("3 h"), "{said}");
    // Of the other session the host said nothing more.
    assert_eq!(
        session_text_of(&mut setup, &build_box().id, SESSION_ON_HOST),
        "no pane"
    );

    // The age counts on with the clock of the window; the host is not
    // asked again for it.
    let asked = setup.core.host_questions.get();
    wait(&mut setup, std::time::Duration::from_secs(600));
    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert!(said.contains("4 h"), "{said}");
    assert_eq!(setup.core.host_questions.get(), asked);

    // A client is told the names, nothing of what runs there.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert!(!format!("{carried:?}").contains("claude"), "{carried:?}");
}

#[gpui::test]
fn a_session_without_a_pane_says_where_it_works_and_that_it_is_connected_elsewhere(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.about.borrow_mut() = vec![SessionOnHost {
        session: WITHOUT_PANE.to_owned(),
        program: None,
        age_seconds: None,
        directory: Some("~/src/mimir".to_owned()),
        attached: true,
    }];
    build_box_without_a_pane(&mut setup);

    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert_eq!(
        said,
        "no pane \u{b7} connected elsewhere \u{b7} ~/src/mimir"
    );
    // A client is told the name alone.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    let carried = format!("{carried:?}");
    assert!(!carried.contains("src/mimir"), "{carried}");
    assert!(!carried.contains("elsewhere"), "{carried}");
}

#[gpui::test]
fn a_directory_from_the_host_that_the_window_would_not_show_is_not_shown(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Something no core lets through: a character that turns the direction
    // of writing.
    *setup.core.about.borrow_mut() = vec![SessionOnHost {
        session: WITHOUT_PANE.to_owned(),
        program: Some("claude".to_owned()),
        age_seconds: None,
        directory: Some("~/src/\u{202e}mimir".to_owned()),
        attached: false,
    }];
    build_box_without_a_pane(&mut setup);

    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert_eq!(said, "claude \u{b7} no pane");
}

#[gpui::test]
fn a_host_without_a_pane_goes_when_its_connection_ends_and_the_user_is_told_the_way_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_without_a_pane(&mut setup);
    assert!(listed_hosts(&mut setup).contains(&"Build box".to_owned()));

    // The connection ends after its while without a user.
    setup.core.host_gone.set(true);
    wait(
        &mut setup,
        workspace::HOSTS_WITHOUT_PANE_EVERY + std::time::Duration::from_millis(50),
    );

    // The window asked whether it stands, not for the sessions (which
    // would use the connection), and lets the host go.
    assert!(setup.core.connection_questions.get() >= 1);
    assert!(!listed_hosts(&mut setup).contains(&"Build box".to_owned()));
    // The user is told what ran there and how to see it again: the
    // profile in the sidebar connects.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(said.contains('2'), "{said}");
    assert!(!says_a_failure(&mut setup));
    assert!(profiles_without_a_pane(&mut setup).contains(&"Build box".to_owned()));

    // Nothing is asked any more once no such host is listed.
    let asked = setup.core.connection_questions.get();
    wait(&mut setup, workspace::HOSTS_WITHOUT_PANE_EVERY * 3);
    assert_eq!(setup.core.connection_questions.get(), asked);
}

#[gpui::test]
fn a_host_with_a_pane_is_not_asked_after_its_connection_on_a_clock(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);

    wait(&mut setup, workspace::HOSTS_WITHOUT_PANE_EVERY * 3);

    assert_eq!(setup.core.connection_questions.get(), 0);
}

#[gpui::test]
fn a_host_found_gone_when_its_last_pane_goes_is_not_listed_and_the_user_is_told_the_way_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // The pane was the connection's last user, and the connection went
    // with it before the host could be asked.
    setup.core.host_gone.set(true);

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert!(!listed_hosts(&mut setup).contains(&"Build box".to_owned()));
    assert!(profiles_without_a_pane(&mut setup).contains(&"Build box".to_owned()));
    // The session that ran there without a pane is not forgotten unsaid.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_session_on_a_host_without_a_pane_opens_under_its_host(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_a_pane(&mut setup);

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionOpenRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: false,
        }]
    );
    setup.announce(4);

    // The new pane stands under the host by its name, not under a host
    // without one.
    let hosts = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|host| {
                let panes: Vec<u64> = host
                    .directories
                    .iter()
                    .flat_map(|directory| directory.rows.iter().map(|row| row.pane.0))
                    .collect();
                (host.host.clone(), panes)
            })
            .collect::<Vec<_>>()
    });
    let build = hosts
        .iter()
        .find(|(host, _)| host == "Build box")
        .expect("the host is listed");
    assert_eq!(build.1, [4]);
    assert!(hosts.iter().all(|(host, _)| !host.is_empty()), "{hosts:?}");
}

#[gpui::test]
fn a_client_reaches_the_sessions_of_a_host_without_a_pane_while_it_is_connected(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_without_a_pane(&mut setup);

    let listed = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert_eq!(
        listed,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![SESSION_ON_HOST.to_owned(), WITHOUT_PANE.to_owned()],
        })
    );

    let ended = carry(
        &mut setup,
        Tool::EndHostSession {
            profile: build_box().id,
            session: SESSION_ON_HOST.to_owned(),
        },
    );
    assert_eq!(ended, Ok(Carried::Changed(Change::SessionEnded {})));
    assert_eq!(
        setup.core.take(),
        [Request::EndHostSession {
            profile: build_box().id,
            session: SESSION_ON_HOST.to_owned(),
        }]
    );

    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::CarryOut(
                    Tool::OpenHostSession {
                        profile: build_box().id,
                        session: WITHOUT_PANE.to_owned(),
                        name: None,
                    },
                    reply,
                ),
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: true,
        }]
    );
    setup.announce(4);
    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");

    // Without the connection a client hears that nothing is known.
    setup.core.host_gone.set(true);
    let listed = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert_eq!(
        listed,
        Ok(Carried::HostSessions {
            connected: false,
            sessions: Vec::new(),
        })
    );
}

#[gpui::test]
fn a_session_whose_pane_was_isolated_stays_hidden_from_clients_after_the_pane_goes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // Pane 3 shows SESSION_ON_HOST and has the keyboard: the user isolates
    // it, and then it goes while its session runs on.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    setup.core.take();

    // The user sees it under the host.
    let listed = without_pane(&mut setup);
    let host = listed
        .iter()
        .find(|(host, _)| host == "Build box")
        .expect("the host is still listed");
    assert!(host.1.contains(&SESSION_ON_HOST.to_owned()));

    // No client hears of it or reaches it.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert_eq!(
        carried,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );
    for end in [false, true] {
        let (profile, session) = (build_box().id, SESSION_ON_HOST.to_owned());
        let tool = if end {
            Tool::EndHostSession { profile, session }
        } else {
            Tool::OpenHostSession {
                profile,
                session,
                name: None,
            }
        };
        let carried = carry(&mut setup, tool);
        assert_eq!(
            carried.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid),
        );
    }
    assert_eq!(setup.core.take(), []);

    // The next run keeps it from clients as well.
    let layout = setup
        .workspace
        .read_with(setup.cx, |workspace, cx| workspace.layout_snapshot(cx));
    assert!(layout.isolated.contains(&SESSION_ON_HOST.to_owned()));

    // A pane the user opens for it is isolated from the start.
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionOpenRequested {
            profile: build_box().id,
            session: SESSION_ON_HOST.to_owned(),
        },
    );
    setup.announce(4);
    let isolated = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.isolated_panes());
    assert!(isolated.contains(&PaneId(4)), "{isolated:?}");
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

#[gpui::test]
fn the_key_asks_the_core_to_let_simple_ai_commands_run_unasked_in_the_active_pane(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    use mimir_ui::workspace::ToggleSimpleCommands;
    let mut setup = open_two(cx);
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleSimpleCommands);

    // The window only asks; the core decides. No mark before it has.
    assert_eq!(
        *events.borrow(),
        [simple_commands_asked(2, true, PaneSite::Local)]
    );
    assert!(painted_at(&mut setup, "pane-simple-2").is_none());

    // The core says it is on: header, sidebar and the line at the bottom
    // say so, for pane 2 only.
    gate_says(&mut setup, &[2], DeveloperMode::default());
    assert!(painted_at(&mut setup, "pane-simple-2").is_some());
    assert!(painted_at(&mut setup, "sidebar-simple-2").is_some());
    assert!(painted_at(&mut setup, "pane-simple-1").is_none());
    assert!(painted_at(&mut setup, "sidebar-simple-1").is_none());
    let unasked = setup.workspace.read_with(setup.cx, |workspace, _| {
        (
            workspace.simple_commands_unasked(PaneId(1)),
            workspace.simple_commands_unasked(PaneId(2)),
        )
    });
    assert_eq!(unasked, (false, true));
    let said = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says it");
    assert!(said.contains('2'), "{said}");

    // The same key asks to switch it off again.
    setup.cx.dispatch_action(ToggleSimpleCommands);
    assert_eq!(
        events.borrow().last(),
        Some(&simple_commands_asked(2, false, PaneSite::Local))
    );
    gate_says(&mut setup, &[], DeveloperMode::default());
    assert!(painted_at(&mut setup, "pane-simple-2").is_none());
    assert!(painted_at(&mut setup, "sidebar-simple-2").is_none());
    // None of this is anything for a program.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn an_ssh_pane_is_switched_only_while_the_developer_mode_with_ssh_is_on(cx: &mut TestAppContext) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    use mimir_ui::workspace::ToggleSimpleCommands;
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    assert_eq!(setup.active(), Some(PaneId(3)));
    let events = told(&mut setup);

    // Without the developer mode and its switch SSH the window does not
    // even ask, and says why.
    for developer in [
        DeveloperMode::default(),
        DeveloperMode {
            on: true,
            ssh: false,
            off_at_start: false,
        },
    ] {
        gate_says(&mut setup, &[], developer);
        setup.cx.dispatch_action(ToggleSimpleCommands);
        assert_eq!(*events.borrow(), [], "{developer:?}");
        let said = setup
            .workspace
            .read_with(setup.cx, |workspace, _| {
                workspace.notice().map(str::to_owned)
            })
            .expect("the window says why");
        assert!(said.contains("SSH"), "{said}");
    }

    let with_ssh = DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: false,
    };
    gate_says(&mut setup, &[], with_ssh);
    setup.cx.dispatch_action(ToggleSimpleCommands);
    assert_eq!(
        *events.borrow(),
        [simple_commands_asked(3, true, PaneSite::Ssh)]
    );
    gate_says(&mut setup, &[3], with_ssh);
    assert!(painted_at(&mut setup, "pane-simple-3").is_some());

    // The core drops it when the mode goes off; the mark goes with it and
    // the window says so.
    gate_says(&mut setup, &[], DeveloperMode::default());
    assert!(painted_at(&mut setup, "pane-simple-3").is_none());
    let said = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says it");
    assert!(said.contains('3'), "{said}");
}

#[gpui::test]
fn an_isolated_pane_is_not_switched(cx: &mut TestAppContext) {
    use mimir_ui::workspace::ToggleSimpleCommands;
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleSimpleCommands);

    assert_eq!(*events.borrow(), []);
    assert!(setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.notice().is_some()));
}

#[gpui::test]
fn the_context_menu_of_a_pane_switches_simple_ai_commands(cx: &mut TestAppContext) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    let at = setup.grid(1).center();
    setup
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    setup
        .cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    let entry = painted_at(&mut setup, "menu-simple-commands").expect("the entry");
    setup.cx.simulate_click(entry.center(), Modifiers::none());

    assert_eq!(
        *events.borrow(),
        [simple_commands_asked(1, true, PaneSite::Local)]
    );
    // The pane's view knows what the core said, for the words of its menu.
    gate_says(&mut setup, &[1], DeveloperMode::default());
    let told_view = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane")
            .read(cx)
            .simple_commands_unasked()
    });
    assert!(told_view);
}

#[gpui::test]
fn the_overview_shows_the_switch_and_its_key_switches_the_row_with_the_cursor(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    use mimir_ui::overview_page::PaneMark;
    let mut setup = open_two(cx);
    gate_says(&mut setup, &[2], DeveloperMode::default());
    let events = told(&mut setup);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert!(overview_has_keyboard(&mut setup));

    let marks = |setup: &mut Setup, pane: u64| {
        overview_page(setup)
            .expect("shown")
            .read_with(setup.cx, |page, _| {
                page.rows()
                    .terminals
                    .iter()
                    .find(|row| row.pane == PaneId(pane))
                    .map(|row| row.marks.clone())
            })
    };
    assert_eq!(marks(&mut setup, 1), Some(vec![]));
    assert_eq!(
        marks(&mut setup, 2),
        Some(vec![PaneMark::SimpleCommandsUnasked])
    );

    // The cursor stands on the first row: the key asks for pane 1.
    setup.cx.simulate_keystrokes("ctrl-shift-x");
    assert_eq!(
        *events.borrow(),
        [simple_commands_asked(1, true, PaneSite::Local)]
    );
    // The page stays, with the keyboard.
    assert!(overview_has_keyboard(&mut setup));
    // On the row of pane 2 it asks to switch it off.
    setup.cx.simulate_keystrokes("down ctrl-shift-x");
    assert_eq!(
        events.borrow().last(),
        Some(&simple_commands_asked(2, false, PaneSite::Local))
    );
}

#[gpui::test]
fn the_mark_stands_in_the_header_and_the_sidebar_at_text_size_14_and_20(cx: &mut TestAppContext) {
    use mimir_core::access::DeveloperMode;
    use mimir_ui::theme::TextSize;
    let mut setup = open_two(cx);
    // A long title, so that the header has to give way somewhere.
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("a very long title ".repeat(4).trim().to_owned()),
    });
    gate_says(&mut setup, &[2], DeveloperMode::default());
    for pixels in [14, 20] {
        let size = TextSize::from_pixels(pixels).expect("a step");
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.set_text_size(size, window, cx)
            });
        setup.cx.run_until_parked();

        let header = setup.header_bounds(2);
        let mark = painted_at(&mut setup, "pane-simple-2")
            .unwrap_or_else(|| panic!("no mark in the header at {pixels}"));
        let slack = px(0.5);
        assert!(
            mark.left() >= header.left() - slack
                && mark.right() <= header.right() + slack
                && mark.top() >= header.top() - slack
                && mark.bottom() <= header.bottom() + slack,
            "at {pixels}: {mark:?} not in {header:?}"
        );
        // It stands before the buttons, which are not covered.
        let close = button(&mut setup, 2, HeaderButton::Close).expect("the close button");
        assert!(mark.right() <= close.left() + slack, "at {pixels}");

        let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
        let row = painted_at(&mut setup, "sidebar-simple-2")
            .unwrap_or_else(|| panic!("no mark in the sidebar at {pixels}"));
        assert!(
            row.left() >= sidebar.left() - slack && row.right() <= sidebar.right() + slack,
            "at {pixels}: {row:?} not in {sidebar:?}"
        );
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

#[gpui::test]
fn rows_under_different_git_directories_are_not_told_apart_by_what_their_headings_say(
    cx: &mut TestAppContext,
) {
    // Pane 1 on "main" in ~/mimir-rs here, pane 3 on "main" in /srv/app
    // on the build box: each under its own heading.
    let mut setup = panes_in_two_worktrees(cx);

    assert_eq!(label_of(&mut setup, 1), "main");
    assert_eq!(label_of(&mut setup, 3), "main");
    // The headers have no headings above them: there they are told apart.
    assert_ne!(heading_of(&mut setup, 1), heading_of(&mut setup, 3));

    // Two rows under the same heading never look alike.
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/mimir-rs")),
        in_git(3, "main", None, Some("/srv/app")),
        in_git(4, "fix/login", Some("hotfix"), Some("/srv/app-hotfix")),
        in_git(5, "main", None, Some("/srv/app")),
    ];
    a_branch_round(&mut setup);
    let (three, five) = (label_of(&mut setup, 3), label_of(&mut setup, 5));
    assert_ne!(three, five);
    assert!(
        three.starts_with("main") && five.starts_with("main"),
        "{three} {five}"
    );
    // Pane 1 has nobody like it under its heading.
    assert_eq!(label_of(&mut setup, 1), "main");
}

#[gpui::test]
fn the_sidebar_groups_the_panes_of_each_host_by_the_git_directory_they_work_in(
    cx: &mut TestAppContext,
) {
    let mut setup = panes_in_two_worktrees(cx);
    let host = build_box().label();

    // A pane outside any repository stands right under its host, before
    // the groups.
    assert_eq!(
        groups_here(&mut setup),
        [(String::new(), vec![2]), ("~/mimir-rs".to_owned(), vec![1])]
    );
    // Two worktrees of one repository are two groups; in a group the panes
    // stand by their numbers, the groups by their first pane.
    assert_eq!(
        groups_on(&mut setup, &host),
        [
            ("/srv/app".to_owned(), vec![3, 5]),
            ("/srv/app-hotfix".to_owned(), vec![4]),
        ]
    );
    // Each group has a heading of its own in the list.
    let headings: Vec<(String, String)> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .lines()
            .into_iter()
            .filter_map(|line| match line {
                mimir_ui::sidebar::Line::Directory { host, path, .. } => Some((host, path)),
                _ => None,
            })
            .collect()
    });
    assert_eq!(headings.len(), 3, "{headings:?}");
    assert_eq!(headings[1], (host.clone(), "/srv/app".to_owned()));
    assert_eq!(headings[2], (host, "/srv/app-hotfix".to_owned()));
}

#[gpui::test]
fn the_digits_run_in_the_order_the_groups_show_the_panes(cx: &mut TestAppContext) {
    let mut setup = panes_in_two_worktrees(cx);

    assert_eq!(
        digits(&mut setup),
        [
            (2, Some(1)),
            (1, Some(2)),
            (3, Some(3)),
            (5, Some(4)),
            (4, Some(5)),
        ]
    );
    setup.cx.simulate_keystrokes("ctrl-shift-4");
    assert_eq!(setup.active(), Some(PaneId(5)));
    setup.cx.simulate_keystrokes("ctrl-shift-1");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("alt-5");
    assert_eq!(setup.active(), Some(PaneId(4)));
}

#[gpui::test]
fn no_client_learns_the_groups_not_even_from_the_order_of_the_panes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    one_more_on_build_box(&mut setup, 4);
    one_more_on_build_box(&mut setup, 5);
    let before = panes_for_the_gate(&mut setup);
    assert_eq!(gate_order(&mut setup), [1, 2, 3, 4, 5]);

    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/mimir-rs")),
        in_git(3, "main", None, Some("/srv/app")),
        in_git(4, "fix/login", Some("hotfix"), Some("/srv/app-hotfix")),
        in_git(5, "feature/x", None, Some("/srv/app")),
    ];
    a_branch_round(&mut setup);

    // The sidebar shows the groups; list_panes is told what it was told
    // before, in the same order, and nothing of a directory.
    assert_eq!(digits(&mut setup)[0], (2, Some(1)));
    let after = panes_for_the_gate(&mut setup);
    assert_eq!(after, before);
    let told = format!("{after:?}");
    for directory in ["mimir-rs", "/srv/app", "hotfix"] {
        assert!(!told.contains(directory), "{directory}: {told}");
    }
}

#[gpui::test]
fn an_isolated_pane_stands_in_its_group_for_the_user_and_is_told_to_no_client(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    one_more_on_build_box(&mut setup, 4);
    // Pane 4 has the keyboard: it is isolated.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [4]);
    one_more_on_build_box(&mut setup, 5);
    *setup.core.branches.borrow_mut() = vec![
        in_git(3, "main", None, Some("/srv/app")),
        in_git(4, "fix/login", Some("hotfix"), Some("/srv/app-hotfix")),
        in_git(5, "feature/x", None, Some("/srv/app")),
    ];
    a_branch_round(&mut setup);

    assert_eq!(
        groups_on(&mut setup, &build_box().label()),
        [
            ("/srv/app".to_owned(), vec![3, 5]),
            ("/srv/app-hotfix".to_owned(), vec![4]),
        ]
    );
    let tags = sidebar_tags_of(&mut setup, 4);
    assert!(tags.iter().any(|tag| tag == "isolated"), "{tags:?}");
    // The gate hears of no directory: not of the isolated pane's, not of
    // the others'.
    let told = format!("{:?}", panes_for_the_gate(&mut setup));
    assert!(!told.contains("/srv/app"), "{told}");
}

#[gpui::test]
fn a_pane_whose_directory_changes_moves_to_its_new_group_with_the_next_answer(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/a")),
        in_git(2, "main", None, Some("~/a")),
        in_git(3, "main", None, Some("~/b")),
    ];
    a_branch_round(&mut setup);
    assert_eq!(
        groups_here(&mut setup),
        [("~/a".to_owned(), vec![1, 2]), ("~/b".to_owned(), vec![3])]
    );

    // The agent in pane 1 went to another worktree. Until the core says
    // so, nothing moves.
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "fix", Some("fix"), Some("~/b-fix")),
        in_git(2, "main", None, Some("~/a")),
        in_git(3, "main", None, Some("~/b")),
    ];
    assert_eq!(groups_here(&mut setup)[0], ("~/a".to_owned(), vec![1, 2]));
    a_branch_round(&mut setup);
    // The groups stand by their first pane: the new one holds pane 1.
    assert_eq!(
        groups_here(&mut setup),
        [
            ("~/b-fix".to_owned(), vec![1]),
            ("~/a".to_owned(), vec![2]),
            ("~/b".to_owned(), vec![3]),
        ]
    );

    // Pane 2 left every repository: it stands under its host, first.
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "fix", Some("fix"), Some("~/b-fix")),
        in_git(3, "main", None, Some("~/b")),
    ];
    a_branch_round(&mut setup);
    assert_eq!(
        groups_here(&mut setup),
        [
            (String::new(), vec![2]),
            ("~/b-fix".to_owned(), vec![1]),
            ("~/b".to_owned(), vec![3]),
        ]
    );

    // The core can say nothing: no group stands as if it were known.
    *setup.core.branches.borrow_mut() = Vec::new();
    a_branch_round(&mut setup);
    assert_eq!(groups_here(&mut setup), [(String::new(), vec![1, 2, 3])]);
}

#[gpui::test]
fn a_directory_the_window_cannot_show_as_it_is_makes_no_group(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let long = format!("/{}", "d".repeat(400));
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/o\u{202e}dd")),
        in_git(2, "main", None, Some(&long)),
        in_git(3, "main", None, Some("")),
    ];
    a_branch_round(&mut setup);

    // The branch is still what the rows say; only the group is not there.
    assert_eq!(groups_here(&mut setup), [(String::new(), vec![1, 2, 3])]);
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_branch(PaneId(1))
        }),
        Some("main".to_owned())
    );
}

/// The heading of a directory in the sidebar.
fn directory_line(setup: &mut Setup, path: &str) -> Bounds<Pixels> {
    use mimir_ui::sidebar::Line;
    sidebar_line(
        setup,
        |line| matches!(line, Line::Directory { path: shown, .. } if shown == path),
    )
}

#[gpui::test]
fn a_pane_dragged_from_its_group_into_a_folder_comes_back_to_its_own_group(
    cx: &mut TestAppContext,
) {
    let mut setup = panes_in_two_worktrees(cx);
    let host = build_box().label();
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("managers", None, cx)
        })
        .expect("made");
    setup.cx.run_until_parked();

    let from = pane_line(&mut setup, 3).center();
    let to = folder_line(&mut setup, &folder).center();
    drag_row(&mut setup, from, to);

    assert_eq!(
        shown_folders(&mut setup),
        [("managers".to_owned(), vec![3])]
    );
    // It is not repeated in its group. The groups stand by the first pane
    // they show, and the digits follow what is shown.
    assert_eq!(
        groups_on(&mut setup, &host),
        [
            ("/srv/app-hotfix".to_owned(), vec![4]),
            ("/srv/app".to_owned(), vec![5]),
        ]
    );
    assert_eq!(digits(&mut setup)[2..], [(4, Some(4)), (5, Some(5))]);
    setup.cx.simulate_keystrokes("ctrl-shift-1");
    assert_eq!(setup.active(), Some(PaneId(3)));

    // Out onto the heading of the other worktree: back under its host, in
    // the group of its own directory.
    let from = pane_line(&mut setup, 3).center();
    let to = directory_line(&mut setup, "/srv/app-hotfix").center();
    drag_row(&mut setup, from, to);

    assert_eq!(shown_folders(&mut setup), [("managers".to_owned(), vec![])]);
    assert_eq!(
        groups_on(&mut setup, &host),
        [
            ("/srv/app".to_owned(), vec![3, 5]),
            ("/srv/app-hotfix".to_owned(), vec![4]),
        ]
    );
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
const ISOLATED_TAG: &str = "isolated";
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
            .as_deref()
                == Some(ISOLATED_TAG))
}

#[gpui::test]
fn a_pane_of_a_server_opens_isolated_and_says_server_in_its_header_and_its_row(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);

    connect_to(&mut setup, mail_server());

    assert_eq!(isolated(&mut setup), [3]);
    // The first tag, before anything else: it gives way last.
    assert_eq!(
        row_tags(&mut setup, 3).first().map(String::as_str),
        Some(SERVER_TAG)
    );
    assert!(setup.cx.debug_bounds("pane-tag-3-0").is_some());
    // The panes of this machine carry no such tag and stay open to
    // clients.
    assert!(row_tags(&mut setup, 1).is_empty());
    // The gate hears of it: the pane is isolated for every client.
    let told: Vec<u64> = panes_for_the_gate(&mut setup)
        .iter()
        .map(|info| info.pane)
        .collect();
    assert!(told.contains(&3), "the gate is told every pane: {told:?}");
}

#[gpui::test]
fn a_pane_of_an_agent_host_or_of_a_profile_without_a_kind_opens_as_before(cx: &mut TestAppContext) {
    for profile in [agent_box(), build_box()] {
        let mut setup = open_two(cx);
        connect_to(&mut setup, profile.clone());
        assert_eq!(isolated(&mut setup), Vec::<u64>::new(), "{profile:?}");
        assert!(
            !row_tags(&mut setup, 3).iter().any(|tag| tag == SERVER_TAG),
            "{profile:?}"
        );
    }
}

#[gpui::test]
fn a_pane_of_a_server_announced_before_the_core_answers_is_isolated_at_once(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // The answer to the request never comes: the window hears of the
    // pane only from the core's event, and cannot yet know whose it is.
    setup.core.host_pane_hangs.set(true);
    setup.core.profiles.borrow_mut().push(mail_server());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");

    setup.announce(3);

    assert_eq!(isolated(&mut setup), [3]);
}

#[gpui::test]
fn a_pane_beside_a_pane_of_a_server_is_isolated_as_well(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to(&mut setup, mail_server());
    setup.core.take();

    setup.split_right(4);

    assert_eq!(isolated(&mut setup), [3, 4]);
}

#[gpui::test]
fn a_session_of_a_server_from_the_last_run_comes_back_isolated(cx: &mut TestAppContext) {
    // The last run had the pane open to clients: what the profile is for
    // counts now.
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![mail_server()],
    );

    assert_eq!(isolated(&mut setup), [2]);
    setup.announce(1);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
}

#[gpui::test]
fn the_user_can_end_the_isolation_of_a_pane_of_a_server(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to(&mut setup, mail_server());
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-i");
    setup.cx.run_until_parked();

    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    // It still says what it is.
    assert_eq!(
        row_tags(&mut setup, 3).first().map(String::as_str),
        Some(SERVER_TAG)
    );
}

#[gpui::test]
fn the_hooks_are_never_offered_for_a_server_and_its_host_is_not_asked_for_claude(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));

    connect_to(&mut setup, mail_server());

    assert_eq!(setup.core.host_files_asked.get(), 0);
    assert_eq!(hooks_offer_of(&mut setup), None);
    assert!(!painted(&mut setup, "hooks-offer-3"));
    // Not even when an agent is found in its pane.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(3, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    assert_eq!(hooks_offer_of(&mut setup), None);
}

#[gpui::test]
fn a_client_reaches_no_host_of_a_server_through_the_window(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(mail_server());
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    setup.core.take();

    for tool in [
        Tool::ConnectProfile {
            profile: mail_server().id,
            name: None,
        },
        Tool::ListHostSessions {
            profile: mail_server().id,
        },
        Tool::OpenHostSession {
            profile: mail_server().id,
            session: SESSION_ON_HOST.to_owned(),
            name: None,
        },
        Tool::EndHostSession {
            profile: mail_server().id,
            session: SESSION_ON_HOST.to_owned(),
        },
        // No port is forwarded to a server for a client, nor ended.
        Tool::AddForward {
            profile: mail_server().id,
            local_port: 3000,
            remote_host: None,
            remote_port: 3000,
        },
        Tool::RemoveForward {
            profile: mail_server().id,
            local_port: 3000,
        },
    ] {
        let carried = carry(&mut setup, tool.clone());
        assert_eq!(
            carried.map_err(|refusal| refusal.code),
            Err(RefusalCode::Barred),
            "{tool:?}"
        );
        assert_eq!(setup.core.take(), [], "{tool:?}");
    }
}

#[gpui::test]
fn the_window_tells_the_gate_what_each_profile_is_for(cx: &mut TestAppContext) {
    use mimir_proto::control::ProfileInfo;
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().extend([
        mail_server(),
        SshProfile {
            purpose: Some(mimir_proto::ssh::SshPurpose::AgentHost),
            ..staging()
        },
    ]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();

    let carried = carry(&mut setup, Tool::ListProfiles {});

    assert_eq!(
        carried,
        Ok(Carried::Profiles(vec![
            ProfileInfo {
                profile: build_box().id,
                name: "Build box".to_owned(),
                purpose: Some(mimir_proto::ssh::SshPurpose::Server),
            },
            ProfileInfo {
                profile: staging().id,
                name: "deploy@staging.example.org".to_owned(),
                purpose: Some(mimir_proto::ssh::SshPurpose::AgentHost),
            },
        ]))
    );
}

#[gpui::test]
fn the_overview_says_server_before_isolated_and_the_sidebar_marks_a_server_without_a_pane(
    cx: &mut TestAppContext,
) {
    use mimir_ui::overview_page::PaneMark;
    let mut setup = open_two(cx);
    // A server without a pane: its row in the sidebar says what it is.
    setup
        .core
        .profiles
        .borrow_mut()
        .extend([mail_server(), staging()]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    let marked: Vec<(String, bool)> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .profiles
            .iter()
            .map(|profile| (profile.label.clone(), profile.server))
            .collect()
    });
    assert_eq!(
        marked,
        [
            ("Build box".to_owned(), true),
            ("deploy@staging.example.org".to_owned(), false),
        ]
    );

    // With a pane: the overview names it first in the state.
    press(&mut setup, "sidebar-profile-0");
    setup.announce(3);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    let page = overview_page(&mut setup).expect("the overview is shown");
    let marks = page.read_with(setup.cx, |page, _| {
        page.rows()
            .terminals
            .iter()
            .find(|row| row.pane == PaneId(3))
            .map(|row| row.marks.clone())
    });
    assert_eq!(marks, Some(vec![PaneMark::Server, PaneMark::Isolated]));
}

#[gpui::test]
fn the_tag_of_a_server_is_painted_at_both_text_sizes(cx: &mut TestAppContext) {
    for pixels in [14, 20] {
        let mut setup = open_two(cx);
        let text_size = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        setup
            .cx
            .update(|window, _| mimir_ui::theme::apply_text_size(text_size, window));
        connect_to(&mut setup, mail_server());
        setup.cx.run_until_parked();

        assert!(
            setup.cx.debug_bounds("pane-tag-3-0").is_some(),
            "header at {pixels}"
        );
        let tag = setup.cx.debug_bounds("pane-tag-3-0").unwrap();
        let header = setup.header_bounds(3);
        assert!(
            tag.right() <= header.right() + px(1.) && tag.left() >= header.left() - px(1.),
            "{tag:?} in {header:?} at {pixels}"
        );
    }
}

// A login with a stored secret that waits for the vault (`docs/SPEC.md`,
// "Gespeichertes Passwort oder Passphrase", "Tresor zu").

#[gpui::test]
fn a_login_that_waits_for_the_vault_is_said_in_the_window_until_it_waits_no_longer(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    assert_eq!(notice_of(&mut setup), None);

    setup.event(Event::LoginWantsVault {
        pane: PaneId(3),
        waits: true,
    });

    // The window says which pane waits, on which host, and where the vault
    // is opened; it is no failure, and nothing goes to a program.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("pane 3"), "{said}");
    assert!(
        said.contains("10.0.0.5") || said.contains("Build box"),
        "{said}"
    );
    assert!(said.contains("Vault"), "{said}");
    let failure = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.notice_is_failure());
    assert!(!failure);
    // The page does not open by itself: the keyboard stays where it was.
    let vault_open = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.vault_page().is_some());
    assert!(!vault_open);
    assert!(setup
        .core
        .take()
        .iter()
        .all(|request| !matches!(request, Request::Input { .. })));

    // The login has what it waited for, or gave up: the line goes.
    setup.event(Event::LoginWantsVault {
        pane: PaneId(3),
        waits: false,
    });
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_word_about_the_vault_for_a_pane_that_is_not_there_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::LoginWantsVault {
        pane: PaneId(9),
        waits: true,
    });
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_waiting_login_whose_pane_is_closed_leaves_no_word_behind(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::LoginWantsVault {
        pane: PaneId(3),
        waits: true,
    });
    assert!(notice_of(&mut setup).is_some());

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(notice_of(&mut setup), None);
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

#[gpui::test]
fn a_client_is_told_the_forwards_the_core_lists(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    setup.core.forwards.borrow_mut().push(dev_server());

    let carried = carry(&mut setup, Tool::ListForwards {});

    assert_eq!(carried, Ok(Carried::Forwards(vec![dev_server()])));
}

#[gpui::test]
fn a_client_forwards_a_port_to_localhost_of_the_host_and_the_user_sees_it(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let carried = carry(&mut setup, add_forward(8080, 5173));

    assert_eq!(carried, Ok(Carried::Done));
    // Without a host named, the forward leads to localhost of the host.
    assert_eq!(
        setup.core.take(),
        [Request::AddForward {
            forward: PortForward {
                profile: build_box().id,
                local_port: 8080,
                remote_host: "localhost".to_owned(),
                remote_port: 5173,
            }
        }]
    );
    // The window says that a client did this, where it listens and where
    // it leads.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("127.0.0.1:8080"), "{notice}");
    assert!(notice.contains("Build box"), "{notice}");
    assert!(!says_a_failure(&mut setup));

    let ended = carry(
        &mut setup,
        Tool::RemoveForward {
            profile: build_box().id,
            local_port: 8080,
        },
    );
    assert_eq!(ended, Ok(Carried::Done));
    assert_eq!(
        setup.core.take(),
        [Request::RemoveForward {
            profile: build_box().id,
            local_port: 8080,
        }]
    );
}

#[gpui::test]
fn a_forward_the_core_refuses_is_refused_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    setup
        .core
        .forward_refusal
        .set(Some(ForwardProblem::NotConnected));

    let carried = carry(&mut setup, add_forward(8080, 5173));

    let refusal = carried.expect_err("refused");
    assert_eq!(refusal.code, RefusalCode::Busy);
    assert!(
        refusal.message.contains("connection"),
        "{}",
        refusal.message
    );
}

#[gpui::test]
fn a_client_cannot_forward_for_a_profile_that_is_not_there(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let carried = carry(
        &mut setup,
        Tool::AddForward {
            profile: "000000000000000000000000000000ff".to_owned(),
            local_port: 8080,
            remote_host: None,
            remote_port: 5173,
        },
    );

    assert_eq!(
        carried.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_question_about_a_forward_names_profile_and_ports_and_warns(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let _verdict = ask_the_user(
        &mut setup,
        7,
        Tool::AddForward {
            profile: build_box().id,
            local_port: 8080,
            remote_host: Some("127.0.0.1".to_owned()),
            remote_port: 5173,
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("Build box"), "{asked}");
    assert!(asked.contains("127.0.0.1:8080"), "{asked}");
    assert!(asked.contains("127.0.0.1:5173"), "{asked}");
    // What it means: every program here reaches the host through it.
    assert!(asked.contains("every program"), "{asked}");
    assert!(!asked.contains(&build_box().id), "{asked}");
    // In German as well.
    let german = mimir_ui::text("question.add_forward_warning", "de");
    assert!(german.contains("jedes Programm"), "{german}");
}

#[gpui::test]
fn the_page_ssh_lists_every_forward_and_ends_one(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    setup.core.forwards.borrow_mut().push(dev_server());

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        page.forwards().to_vec()
    });
    assert_eq!(shown, [dev_server()]);
    assert!(setup.cx.debug_bounds("ssh-forward-0").is_some());
    setup.core.take();

    press(&mut setup, "ssh-forward-end-0");

    assert_eq!(
        setup.core.take(),
        [Request::RemoveForward {
            profile: build_box().id,
            local_port: 3000,
        }]
    );
}

#[gpui::test]
fn without_a_forward_the_page_ssh_says_there_is_none(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    assert!(setup.cx.debug_bounds("ssh-forwards-none").is_some());
    assert!(setup.cx.debug_bounds("ssh-forward-0").is_none());
}

#[gpui::test]
fn the_editor_of_a_profile_forwards_a_port_to_localhost_of_its_host(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-edit-0");
    setup.core.take();

    type_into_ssh_field(&mut setup, "forward-local", "8080");
    type_into_ssh_field(&mut setup, "forward-remote", "5173");
    press(&mut setup, "ssh-forward-add");

    assert_eq!(
        setup.core.take(),
        [Request::AddForward {
            forward: PortForward {
                profile: build_box().id,
                local_port: 8080,
                remote_host: "localhost".to_owned(),
                remote_port: 5173,
            }
        }]
    );
    // The editor stays, and nothing of the profile was saved.
    assert_eq!(ssh_rows(&mut setup).0, SshView::Editor);
}

#[gpui::test]
fn a_forward_the_core_refuses_in_the_editor_says_why_there(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    setup
        .core
        .forward_refusal
        .set(Some(ForwardProblem::NotConnected));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-edit-0");

    type_into_ssh_field(&mut setup, "forward-local", "8080");
    type_into_ssh_field(&mut setup, "forward-remote", "5173");
    press(&mut setup, "ssh-forward-add");

    assert!(setup.cx.debug_bounds("ssh-forward-problem").is_some());
    // A port here below 1024 is not even sent.
    setup.core.take();
    setup.workspace.update(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").clone();
        page.update(cx, |page, cx| page.set_forward_ports("80", "5173", cx));
    });
    setup.cx.run_until_parked();
    press(&mut setup, "ssh-forward-add");
    assert_eq!(setup.core.take(), []);
    assert!(setup.cx.debug_bounds("ssh-forward-problem").is_some());
}

#[gpui::test]
fn a_client_is_not_told_of_the_forwards_of_a_server(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup
        .core
        .profiles
        .borrow_mut()
        .extend([mail_server(), staging()]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    let to_staging = PortForward {
        profile: staging().id,
        local_port: 3001,
        ..dev_server()
    };
    // `dev_server` names the id of the mail server here.
    setup
        .core
        .forwards
        .borrow_mut()
        .extend([dev_server(), to_staging.clone()]);

    let carried = carry(&mut setup, Tool::ListForwards {});

    assert_eq!(carried, Ok(Carried::Forwards(vec![to_staging])));
}

// Arranging the window for a client, and the sessions of this machine
// (21 December 2026: the gaps of the parity test). Each tool does what
// the key, the click or the drag of the user does.

/// Gives a pane the keyboard and isolates it, as the user does.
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

#[gpui::test]
fn a_client_shows_and_hides_the_sidebar_as_its_key_does(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert!(sidebar_shown_now(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::HideSidebar {}),
        Ok(Carried::Changed(Change::SidebarHidden {}))
    );
    assert!(!sidebar_shown_now(&mut setup));
    // Hidden already: nothing changed.
    assert_eq!(
        carry(&mut setup, Tool::HideSidebar {}),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert_eq!(
        carry(&mut setup, Tool::ShowSidebar {}),
        Ok(Carried::Changed(Change::SidebarShown {}))
    );
    assert!(sidebar_shown_now(&mut setup));
    // The key and the tool are one way: the key hides it again.
    setup.cx.dispatch_action(ToggleSidebar);
    assert!(!sidebar_shown_now(&mut setup));
    // The keyboard stayed in the pane that had it.
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(2, b"x")));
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
    }
}

#[gpui::test]
fn a_page_is_shown_for_a_client_without_the_keyboard(cx: &mut TestAppContext) {
    use mimir_proto::control::Page;
    let mut setup = open_two(cx);
    for page in Page::ALL {
        assert!(!page_shown(&mut setup, page));

        assert_eq!(
            carry(&mut setup, Tool::ShowPage { page }),
            Ok(Carried::Changed(Change::PageShown { page }))
        );

        // The page is there, as its shortcut brings it, but the keyboard
        // is not in it: a client does not give it away.
        assert!(page_shown(&mut setup, page), "{page:?}");
        assert!(!page_has_keyboard(&mut setup, page), "{page:?}");
        assert_eq!(setup.active(), Some(PaneId(2)));
        // Shown already: nothing changed.
        assert_eq!(
            carry(&mut setup, Tool::ShowPage { page }),
            Ok(Carried::Changed(Change::Nothing {}))
        );
        // Escape takes the user back to the panes, as from any page.
        setup.cx.simulate_keystrokes("escape");
        assert!(!page_shown(&mut setup, page), "{page:?}");
        assert_eq!(setup.active(), Some(PaneId(2)));
    }
}

#[gpui::test]
fn a_page_a_client_asks_for_comes_when_the_user_leaves_the_open_one(cx: &mut TestAppContext) {
    use mimir_proto::control::Page;
    let mut setup = open_two(cx);
    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::ShowPage { page: Page::Log }),
        Ok(Carried::Changed(Change::PageShown { page: Page::Log }))
    );

    // The page of the user stays, with the keyboard; the log waits.
    assert!(settings_shown(&mut setup));
    assert!(!audit_shown(&mut setup));
    assert!(page_has_keyboard(&mut setup, Page::Settings));

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert!(audit_shown(&mut setup));
    assert!(!page_has_keyboard(&mut setup, Page::Log));

    // A page asked for while another is open does not come once the user
    // has chosen a pane.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.simulate_keystrokes("ctrl-,");
    assert_eq!(
        carry(&mut setup, Tool::ShowPage { page: Page::Ssh }),
        Ok(Carried::Changed(Change::PageShown { page: Page::Ssh }))
    );
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert!(!settings_shown(&mut setup));
    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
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

#[gpui::test]
fn a_client_folds_the_groups_of_the_sidebar_as_the_keys_do(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::Target;
    let mut setup = panes_in_two_worktrees(cx);
    let hosts: Vec<String> = groups_of(&mut setup)
        .into_iter()
        .map(|(host, _)| host)
        .collect();
    let (here, build_box) = (hosts[0].clone(), hosts[1].clone());

    // The Git directory pane 3 stands in, by the pane.
    let app = Target::Directory {
        host: build_box.clone(),
        path: "/srv/app".to_owned(),
    };
    assert_eq!(
        carry(&mut setup, fold(None, None, Some(3), true)),
        Ok(Carried::Changed(Change::GroupFolded { folded: true }))
    );
    assert!(group_folded(&mut setup, &app));
    // Folded already: nothing changed.
    assert_eq!(
        carry(&mut setup, fold(None, None, Some(5), true)),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert_eq!(
        carry(&mut setup, fold(None, None, Some(3), false)),
        Ok(Carried::Changed(Change::GroupFolded { folded: false }))
    );
    assert!(!group_folded(&mut setup, &app));

    // A host by its name, as list_panes gives it; this machine as well.
    for host in [&build_box, &here] {
        assert_eq!(
            carry(&mut setup, fold(None, Some(host.as_str()), None, true)),
            Ok(Carried::Changed(Change::GroupFolded { folded: true }))
        );
        assert!(group_folded(&mut setup, &Target::Host(host.clone())));
    }

    // A folder by its id.
    let folder = setup
        .workspace
        .update_in(setup.cx, |workspace, _, cx| {
            workspace.create_folder("ops", None, cx)
        })
        .expect("a folder is made");
    assert_eq!(
        carry(&mut setup, fold(Some(folder.as_str()), None, None, true)),
        Ok(Carried::Changed(Change::GroupFolded { folded: true }))
    );
    assert!(group_folded(&mut setup, &Target::Folder(folder)));

    // What is no group of the sidebar is none for a client either: a pane
    // in no Git directory, a host nothing stands on, a folder not there.
    for wrong in [
        fold(None, None, Some(2), true),
        fold(None, Some("nowhere"), None, true),
        fold(Some("0123456789abcdef0123456789abcdef"), None, None, true),
    ] {
        let answer = carry(&mut setup, wrong.clone());
        assert_eq!(
            answer.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid),
            "{wrong:?}"
        );
    }
}

#[gpui::test]
fn a_group_only_isolated_panes_make_is_folded_for_no_client(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::Target;
    let mut setup = panes_in_two_worktrees(cx);
    let build_box = groups_of(&mut setup)[1].0.clone();
    // Every pane on the build box is isolated.
    for pane in [3, 4, 5] {
        isolate(&mut setup, pane);
    }

    let on_the_host = carry(&mut setup, fold(None, Some(build_box.as_str()), None, true));
    let nowhere = carry(&mut setup, fold(None, Some("nowhere"), None, true));
    // The directory of an isolated pane, by that pane: as a pane that is
    // not there.
    let by_pane = carry(&mut setup, fold(None, None, Some(3), true));

    // The same answer as for a host that is not there, word for word.
    assert_eq!(on_the_host, nowhere);
    assert!(on_the_host.is_err());
    assert!(refused_as_unknown(&by_pane));
    // Nothing of the sidebar changed.
    assert!(!group_folded(&mut setup, &Target::Host(build_box.clone())));
    assert!(!group_folded(
        &mut setup,
        &Target::Directory {
            host: build_box,
            path: "/srv/app".to_owned(),
        }
    ));
}

/// Whether two shares are the same but for rounding.
fn same_share(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[gpui::test]
fn a_client_moves_a_border_as_a_drag_does(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert_eq!(setup.shares(), [vec![0.5, 0.5]]);

    assert_eq!(
        carry(
            &mut setup,
            Tool::ResizeSplit {
                pane: 1,
                side: Side::Right,
                percent: 20,
            }
        ),
        Ok(Carried::Changed(Change::SplitResized { pane: 1 }))
    );
    let shares = setup.shares();
    assert!(
        same_share(shares[0][0], 0.7) && same_share(shares[0][1], 0.3),
        "{shares:?}"
    );

    // Every pane keeps its least share, as under the pointer.
    carry(
        &mut setup,
        Tool::ResizeSplit {
            pane: 1,
            side: Side::Right,
            percent: 90,
        },
    )
    .expect("the border moves as far as it may");
    let shares = setup.shares();
    assert!(shares[0][1] >= 0.05 - 1e-4, "{shares:?}");

    // No border below pane 1, none right of pane 2: refused, and nothing
    // moved.
    let before = setup.shares();
    for (pane, side) in [(1, Side::Below), (2, Side::Right)] {
        let answer = carry(
            &mut setup,
            Tool::ResizeSplit {
                pane,
                side,
                percent: 10,
            },
        );
        assert_eq!(
            answer.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid)
        );
    }
    assert_eq!(setup.shares(), before);

    // An isolated pane is not there for a client.
    isolate(&mut setup, 1);
    let answer = carry(
        &mut setup,
        Tool::ResizeSplit {
            pane: 1,
            side: Side::Right,
            percent: -10,
        },
    );
    assert!(refused_as_unknown(&answer), "{answer:?}");
    assert_eq!(setup.shares(), before);
}

#[gpui::test]
fn a_client_moves_a_pane_as_a_drag_of_its_header_does(cx: &mut TestAppContext) {
    use mimir_proto::control::PaneSide;
    let mut setup = open_three(cx);
    assert_eq!(setup.shape(), "[1 2 3]");

    assert_eq!(
        carry(
            &mut setup,
            Tool::MovePane {
                pane: 3,
                beside: 1,
                side: PaneSide::Left,
            }
        ),
        Ok(Carried::Changed(Change::PaneMoved { pane: 3 }))
    );
    assert_eq!(setup.shape(), "[3 1 2]");
    // The keyboard stays where it was.
    assert_eq!(setup.active(), Some(PaneId(3)));
    carry(
        &mut setup,
        Tool::MovePane {
            pane: 1,
            beside: 2,
            side: PaneSide::Below,
        },
    )
    .expect("moved");
    assert_eq!(setup.shape(), "[3 {2 1}]");
    // Nothing was closed or ended on the way.
    assert!(!setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::ClosePane { .. })));

    // Beside an isolated pane: as beside one that is not there.
    isolate(&mut setup, 2);
    let isolated_beside = carry(
        &mut setup,
        Tool::MovePane {
            pane: 3,
            beside: 2,
            side: PaneSide::Left,
        },
    );
    let missing_beside = carry(
        &mut setup,
        Tool::MovePane {
            pane: 3,
            beside: 404,
            side: PaneSide::Left,
        },
    );
    assert!(refused_as_unknown(&isolated_beside));
    assert_eq!(isolated_beside, missing_beside);
    assert_eq!(setup.shape(), "[3 {2 1}]");

    // A minimised pane stands nowhere to be put beside.
    carry(&mut setup, Tool::MinimizePane { pane: 1 }).expect("minimised");
    let answer = carry(
        &mut setup,
        Tool::MovePane {
            pane: 3,
            beside: 1,
            side: PaneSide::Right,
        },
    );
    assert_eq!(
        answer.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
}

#[gpui::test]
fn a_client_sets_the_widths_of_the_sidebar_and_the_agent_panel_within_their_limits(
    cx: &mut TestAppContext,
) {
    use mimir_proto::control::WindowPart;
    /// The width the window says the part got.
    fn width_of(setup: &mut Setup, part: WindowPart, width: u32) -> u32 {
        match carry(setup, Tool::SetWidth { part, width }) {
            Ok(Carried::Changed(Change::WidthSet { part: told, width })) => {
                assert_eq!(told, part);
                width
            }
            other => panic!("{other:?}"),
        }
    }
    fn sidebar_now(setup: &mut Setup) -> f32 {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).width()
        })
    }
    let mut setup = open_two(cx);
    let window = setup
        .cx
        .update(|window, _| f32::from(window.viewport_size().width));

    // The sidebar as wide as asked, where that fits.
    assert_eq!(width_of(&mut setup, WindowPart::Sidebar, 300), 300);
    assert!((sidebar_now(&mut setup) - 300.).abs() < 0.5);
    // No narrower than it shows something, no wider than half of what it
    // shares with the panes.
    let least = width_of(&mut setup, WindowPart::Sidebar, 1);
    assert_eq!(least, mimir_ui::theme::SIDEBAR_MIN_WIDTH.round() as u32);
    let most = width_of(&mut setup, WindowPart::Sidebar, 4000);
    assert!(most < 4000 && (most as f32) <= window / 2. + 1., "{most}");
    assert!((sidebar_now(&mut setup) - most as f32).abs() < 0.5);

    // The agent panel by the same rule as its edge under the pointer.
    for wanted in [400, 1, 4000] {
        let got = width_of(&mut setup, WindowPart::AgentPanel, wanted);
        let held = workspace::held_agent_width(wanted as f32, window);
        assert_eq!(got, held.round() as u32, "{wanted}");
    }
}

#[gpui::test]
fn a_client_lists_opens_and_ends_the_sessions_of_this_machine(cx: &mut TestAppContext) {
    use mimir_proto::control::THIS_MACHINE;
    let mut setup = open_with_a_local_session(cx);
    let local = || THIS_MACHINE.to_owned();

    // pane-1 has its pane: it is reached as a pane, not here.
    assert_eq!(
        carry(&mut setup, Tool::ListHostSessions { profile: local() }),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec!["pane-2".to_owned()],
        })
    );

    // Ending one asks the core, and the user sees that a client did.
    setup.core.take();
    assert_eq!(
        carry(
            &mut setup,
            Tool::EndHostSession {
                profile: local(),
                session: "pane-2".to_owned(),
            }
        ),
        Ok(Carried::Changed(Change::SessionEnded {}))
    );
    assert!(setup.core.take().contains(&Request::EndSession {
        session: "pane-2".to_owned(),
    }));
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains("pane-2"), "{note}");

    // Opening one gives it a pane, as choosing it in the sidebar does.
    *setup.core.here.borrow_mut() = vec!["pane-1".to_owned(), "pane-3".to_owned()];
    carry(&mut setup, Tool::ListHostSessions { profile: local() }).expect("listed");
    setup.core.take();
    let opened = carry(
        &mut setup,
        Tool::OpenHostSession {
            profile: local(),
            session: "pane-3".to_owned(),
            name: None,
        },
    );
    assert!(matches!(opened, Ok(Carried::Opened { .. })), "{opened:?}");
    assert!(setup.core.take().contains(&Request::OpenPane {
        command: None,
        directory: None,
        session: Some("pane-3".to_owned()),
        columns: 80,
        rows: 24,
    }));

    // A session the core did not list, and the session a pane shows, are
    // none to open or end: nothing is asked of the core.
    for session in ["pane-9", "pane-1"] {
        for tool in [
            Tool::OpenHostSession {
                profile: local(),
                session: session.to_owned(),
                name: None,
            },
            Tool::EndHostSession {
                profile: local(),
                session: session.to_owned(),
            },
        ] {
            let answer = carry(&mut setup, tool.clone());
            assert_eq!(
                answer.map_err(|refusal| refusal.code),
                Err(RefusalCode::Invalid),
                "{tool:?}"
            );
        }
    }
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::OpenPane { .. } | Request::EndSession { .. }
    )));
}

#[gpui::test]
fn a_session_of_this_machine_whose_pane_was_isolated_is_kept_from_clients(cx: &mut TestAppContext) {
    use mimir_proto::control::THIS_MACHINE;
    let mut setup = open_with_a_local_session(cx);
    // The user isolates pane 1, which shows pane-1, and it goes; its
    // session runs on without it.
    isolate(&mut setup, 1);
    setup.event(Event::PaneClosed { pane: PaneId(1) });

    let listed = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: THIS_MACHINE.to_owned(),
        },
    );
    assert_eq!(
        listed,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec!["pane-2".to_owned()],
        })
    );
    // Opening or ending it is refused as for a session that is not there.
    setup.core.take();
    let end = |session: &str| Tool::EndHostSession {
        profile: THIS_MACHINE.to_owned(),
        session: session.to_owned(),
    };
    let isolated = carry(&mut setup, end("pane-1"));
    let missing = carry(&mut setup, end("pane-9"));
    assert!(isolated.is_err());
    assert_eq!(isolated, missing);
    let open = carry(
        &mut setup,
        Tool::OpenHostSession {
            profile: THIS_MACHINE.to_owned(),
            session: "pane-1".to_owned(),
            name: None,
        },
    );
    assert!(open.is_err());
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::OpenPane { .. } | Request::EndSession { .. }
    )));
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

/// The page "Verlauf" of a pane says the pane as the sidebar says it: its
/// digit and its name there, never the internal number alone.
#[gpui::test]
fn the_record_of_a_pane_is_named_as_the_sidebar_names_it(cx: &mut TestAppContext) {
    use mimir_ui::record_page::RecordFor;
    let setup = open_two(cx);
    // The rows of the sidebar, as it shows them.
    let rows: Vec<mimir_ui::sidebar::AgentRow> =
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            let overview = workspace.sidebar().read(cx).overview();
            overview
                .hosts
                .iter()
                .flat_map(|host| &host.directories)
                .flat_map(|directory| &directory.rows)
                .chain(overview.folders.iter().flat_map(|folder| &folder.rows))
                .cloned()
                .collect()
        });
    assert!(rows.len() >= 2, "{rows:?}");
    for row in rows {
        let of = setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.pane_record_for(row.pane));
        let RecordFor::Pane { name, digit, .. } = of else {
            panic!("a pane")
        };
        assert_eq!(name, row.label, "{row:?}");
        assert_eq!(digit, row.digit, "{row:?}");
        assert!(!name.is_empty(), "{row:?}");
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

#[gpui::test]
fn the_context_menu_of_a_pane_shows_the_record_of_that_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.take();
    let at = setup.grid(1).center();
    setup
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    setup
        .cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    let entry = painted_at(&mut setup, "menu-record").expect("the entry");
    setup.cx.simulate_click(entry.center(), Modifiers::none());
    setup.cx.run_until_parked();

    assert_eq!(record_page_of(&mut setup), Some(pane_record(1)));
    assert!(record_asked_for(&setup.core.take(), 1));
}

#[gpui::test]
fn the_pane_menu_writes_the_command_of_a_key_into_the_pane_without_enter(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());

    insert_public_key(&mut setup, 1);
    // What the menu asked on its way (the remote of the pane) is not what
    // this test is about.
    setup.core.take();
    let picker = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.key_picker());
    assert_eq!(
        picker,
        Some((PaneId(1), vec![listed_key().id])),
        "the keys, for the pane the menu was opened in"
    );
    let into = painted_at(&mut setup, "key-picker-into-pane-0").expect("into the pane");
    setup.cx.simulate_click(into.center(), Modifiers::none());
    setup.cx.run_until_parked();

    // Exactly the command, as the user's own paste, and no Enter.
    let command = listed_key().install_command;
    assert!(!command.contains(['\n', '\r']));
    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: command,
            confirmed: false,
        }]
    );
}

#[gpui::test]
fn the_pane_menu_copies_the_command_and_the_public_key(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());
    insert_public_key(&mut setup, 2);
    setup.core.take();

    let command = painted_at(&mut setup, "key-picker-command-0").expect("copy the command");
    setup.cx.simulate_click(command.center(), Modifiers::none());
    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(listed_key().install_command));
    let public = painted_at(&mut setup, "key-picker-public-0").expect("copy the public key");
    setup.cx.simulate_click(public.center(), Modifiers::none());
    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(listed_key().public_key));
    // Copying sends nothing to any pane.
    assert_eq!(setup.core.take(), []);

    let close = painted_at(&mut setup, "key-picker-close").expect("close");
    setup.cx.simulate_click(close.center(), Modifiers::none());
    setup.cx.run_until_parked();
    assert!(painted_at(&mut setup, "key-picker").is_none());
}

#[gpui::test]
fn the_three_buttons_of_each_key_stand_together_inside_the_window_at_every_width_and_size(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let second = mimir_proto::ssh::SshKeyInfo {
        id: "fedcba9876543210fedcba9876543210".to_owned(),
        name: "Work".to_owned(),
        ..listed_key()
    };
    setup
        .core
        .ssh_keys
        .borrow_mut()
        .extend([listed_key(), second]);
    insert_public_key(&mut setup, 1);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1200., 640.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            for index in 0..2 {
                let button = |setup: &mut Setup, what: &str| {
                    painted_at(setup, &format!("key-picker-{what}-{index}"))
                        .unwrap_or_else(|| panic!("no {what} of key {index} at {at}"))
                };
                let into = button(&mut setup, "into-pane");
                let command = button(&mut setup, "command");
                let public = button(&mut setup, "public");
                // One line, in their order.
                for other in [command, public] {
                    assert!(
                        (other.top() - into.top()).abs() < px(1.),
                        "key {index} at {at}: {into:?} {other:?}"
                    );
                }
                assert!(into.right() <= command.left() && command.right() <= public.left());
                // Inside the window.
                assert!(
                    into.left() >= px(0.) && public.right() <= px(width) + px(0.5),
                    "key {index} at {at}: {into:?} .. {public:?}"
                );
                // The words of the key are beside the buttons or above
                // them, never over them.
                let words = button(&mut setup, "words");
                assert!(
                    words.right() <= into.left() + px(0.5)
                        || words.bottom() <= into.top() + px(0.5),
                    "key {index} at {at}: {words:?} {into:?}"
                );
            }
            // Both keys are laid out alike: their buttons start in the same
            // column.
            let first = painted_at(&mut setup, "key-picker-into-pane-0").expect("key 0");
            let second = painted_at(&mut setup, "key-picker-into-pane-1").expect("key 1");
            assert!(
                (first.left() - second.left()).abs() < px(1.),
                "at {at}: {first:?} {second:?}"
            );
        }
    }
}

#[gpui::test]
fn a_hardware_key_that_refuses_its_pin_is_said_and_made_without_it_only_when_asked(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    press(&mut setup, "ssh-way-hardware-key");
    type_into_ssh_field(&mut setup, "key-name", "Stick");
    setup.core.take();
    press(&mut setup, "ssh-make-hardware-key");
    let asked = setup.core.take();
    let Some(Request::MakeHardwareSshKey {
        name,
        verify_required: true,
        ..
    }) = asked.first()
    else {
        panic!("the PIN on every use first: {asked:?}");
    };
    assert_eq!(name, "Stick");
    // The fake core opened a pane for ssh-keygen; it refused the PIN.
    let pane = PaneId(setup.core.panes_opened.get());
    setup.event(Event::SshKeyMade {
        pane,
        outcome: mimir_proto::SshKeygenOutcome::VerifyRequiredUnsupported,
    });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .keygen_retry()
            .map(str::to_owned)),
        Some("Stick".to_owned())
    );
    assert!(painted_at(&mut setup, "keygen-retry").is_some());
    // Nothing more happens without the user.
    assert_eq!(setup.core.take(), []);

    let without = painted_at(&mut setup, "keygen-without-pin").expect("the offer");
    setup.cx.simulate_click(without.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let asked = setup.core.take();
    assert!(
        matches!(
            asked.first(),
            Some(Request::MakeHardwareSshKey {
                verify_required: false,
                ..
            })
        ),
        "{asked:?}"
    );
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

#[gpui::test]
fn the_pane_of_ssh_keygen_is_named_for_the_key_it_makes_without_a_stored_name(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let pane = make_stick_from_the_page(&mut setup);

    // Where the user looks now: the pane, called for what runs in it.
    assert!(!ssh_shown(&mut setup));
    let heading = heading_of(&mut setup, pane).expect("a heading");
    assert_eq!(heading, "ssh-keygen: new key Stick");
    assert_eq!(label_of(&mut setup, pane), "ssh-keygen: new key Stick");
    // No name of the pane: nothing of it is kept.
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .pane_name(PaneId(pane))
            .map(str::to_owned)),
        None
    );
}

#[gpui::test]
fn a_key_made_on_the_hardware_key_from_the_page_ssh_leads_back_to_its_profile(
    cx: &mut TestAppContext,
) {
    // In both orders in which the core may tell the end.
    for made_first in [true, false] {
        let mut setup = open_two(cx);
        let pane = make_stick_from_the_page(&mut setup);
        let made = Event::SshKeyMade {
            pane: PaneId(pane),
            outcome: mimir_proto::SshKeygenOutcome::Made {
                key: mimir_proto::ssh::SshKeyInfo {
                    name: "Stick".to_owned(),
                    ..listed_key()
                },
            },
        };
        if made_first {
            setup.event(made.clone());
        }
        setup.event(Event::PaneExited {
            pane: PaneId(pane),
            exit: Exit::Code(0),
        });
        assert!(setup
            .core
            .take()
            .contains(&Request::ClosePane { pane: PaneId(pane) }));
        setup.event(Event::PaneClosed { pane: PaneId(pane) });
        if !made_first {
            setup.event(made);
        }
        setup.cx.run_until_parked();

        // The page SSH, with the profile as the user left it.
        assert!(ssh_shown(&mut setup), "made first: {made_first}");
        assert!(
            painted_at(&mut setup, "ssh-field-key-name").is_some(),
            "the editor is kept, made first: {made_first}"
        );
        let said = notice_of(&mut setup).expect("the user is told");
        assert!(said.contains("Stick"), "{said}");
    }
}

#[gpui::test]
fn a_key_that_was_not_made_keeps_its_pane_and_the_page_stays_away(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let pane = make_stick_from_the_page(&mut setup);
    setup.event(Event::SshKeyMade {
        pane: PaneId(pane),
        outcome: mimir_proto::SshKeygenOutcome::Failed,
    });
    setup.event(Event::PaneExited {
        pane: PaneId(pane),
        exit: Exit::Code(1),
    });
    setup.cx.run_until_parked();

    // The words of ssh-keygen are read in the pane.
    assert!(!ssh_shown(&mut setup));
    assert!(setup.pane_bounds(pane).size.width > px(0.));
}

#[gpui::test]
fn ctrl_shift_h_shows_the_record_of_the_active_pane_from_anywhere_and_escape_leaves_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();

    // From the pane that has the keyboard.
    setup.cx.simulate_keystrokes("ctrl-shift-h");
    setup.cx.run_until_parked();
    assert_eq!(record_page_of(&mut setup), Some(pane_record(2)));
    let asked = setup.core.take();
    assert!(record_asked_for(&asked, 2));
    // The key is the window's: nothing of it reaches the program.
    assert!(!asked
        .iter()
        .any(|request| matches!(request, Request::Input { .. })));

    // Escape leaves the page; the pane is back.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert_eq!(record_page_of(&mut setup), None);

    // From another page: the record takes its place.
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    assert!(settings_shown(&mut setup));
    setup.cx.simulate_keystrokes("ctrl-shift-h");
    setup.cx.run_until_parked();
    assert!(!settings_shown(&mut setup));
    assert_eq!(record_page_of(&mut setup), Some(pane_record(2)));
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    // An isolated pane too: isolation is about clients, not about what the
    // user sees in the window.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    setup.core.take();
    setup.cx.simulate_keystrokes("ctrl-shift-h");
    setup.cx.run_until_parked();
    assert_eq!(record_page_of(&mut setup), Some(pane_record(2)));
    assert!(record_asked_for(&setup.core.take(), 2));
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

#[gpui::test]
fn server_never_gives_way_in_a_narrow_header_the_name_is_cut_at_text_sizes_12_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    let buttons = [
        HeaderButton::AgentPanel,
        HeaderButton::SplitRight,
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ];
    for pixels in [12, 14, 20] {
        set_text_size_of(&mut setup, pixels);
        let scale = pixels as f32 / 14.;
        let mut checked = 0;
        for width in (300..=1800).rev().step_by(50) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            let header = setup.header_bounds(3);
            // A header narrower than the room it keeps for a title before
            // it shows a single button has no room for a word at all.
            if f32::from(header.size.width) < 80. * scale {
                continue;
            }
            checked += 1;
            let at = format!("{width} px, text size {pixels}");
            let tags = header_tags_of(&mut setup, 3);
            assert_eq!(
                tags.first().map(|(text, _)| text.as_str()),
                Some(SERVER_TAG),
                "Server gave way at {at}: {tags:?}"
            );
            let chip = painted_at(&mut setup, "pane-tag-3-0")
                .unwrap_or_else(|| panic!("no Server in the header at {at}"));
            let slack = px(0.5);
            assert!(chip.left() >= header.left() - slack, "{at}");
            assert!(chip.right() <= header.right() + slack, "{at}");
            assert!(chip.top() >= header.top() - slack, "{at}");
            assert!(chip.bottom() <= header.bottom() + slack, "{at}");
            // Before every button that is there, which it does not cover.
            for button in buttons {
                let place = setup.workspace.read_with(setup.cx, |workspace, _| {
                    workspace.header_button_bounds(PaneId(3), button)
                });
                if let Some(place) = place {
                    assert!(
                        chip.right() <= place.left() + px(1.),
                        "{at}: over {button:?}"
                    );
                }
            }
            // The name is cut before it, never laid over it.
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(3))
            });
            if let Some(name) = name {
                assert!(name.right() <= chip.left() + px(1.), "{at}: over the name");
            }
        }
        assert!(checked > 5, "too few widths checked at text size {pixels}");
    }
}

#[gpui::test]
fn server_never_gives_way_in_the_row_of_the_sidebar_the_label_is_cut_at_text_sizes_12_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    for pixels in [12, 14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1800., 900.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
            let chip = painted_at(&mut setup, "sidebar-server-3")
                .unwrap_or_else(|| panic!("no Server in the row at {at}"));
            let slack = px(0.5);
            assert!(
                chip.left() >= sidebar.left() - slack && chip.right() <= sidebar.right() + slack,
                "{at}: {chip:?} not in {sidebar:?}"
            );
        }
    }
}

// "isolated" never gives way either (docs/SPEC.md, "Isolierte Panes"):
// a tag in the header and the row, not words at the end of the name that
// a narrow header cuts.

#[gpui::test]
fn an_isolated_pane_says_so_with_a_tag_that_never_gives_way_at_text_sizes_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("a very long title of a shell ".repeat(4).trim().to_owned()),
    });
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1800., 1200., 900., 640.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let header = setup.header_bounds(2);
            // A header with no room for a word has none for a tag either.
            if f32::from(header.size.width) < 80. * pixels as f32 / 14. {
                continue;
            }
            // First in the header, painted inside it, and the name is cut
            // before it. Where the header is too narrow for the word, its
            // sign stands there, with the word on hover (owner's decision
            // D9).
            let tags = header_words(&mut setup, 2);
            assert!(
                tags.first().is_some_and(|first| is_isolated_mark(first)),
                "{tags:?} at {at}"
            );
            let chip = painted_at(&mut setup, "pane-tag-2-0")
                .unwrap_or_else(|| panic!("no tag in the header at {at}"));
            assert!(
                chip.left() >= header.left() - px(0.5) && chip.right() <= header.right() + px(0.5),
                "{chip:?} in {header:?} at {at}"
            );
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(2))
            });
            if let Some(name) = name {
                assert!(name.right() <= chip.left() + px(1.), "{at}: over the name");
            }
            // The name itself no longer carries it.
            let heading = heading_of(&mut setup, 2).expect("a heading");
            assert!(!heading.contains(ISOLATED_TAG), "{heading} at {at}");
            // And in the row of the sidebar.
            let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
            let row_chip = painted_at(&mut setup, "sidebar-isolated-2")
                .unwrap_or_else(|| panic!("no tag in the row at {at}"));
            assert!(
                row_chip.left() >= sidebar.left() - px(0.5)
                    && row_chip.right() <= sidebar.right() + px(0.5),
                "{row_chip:?} in {sidebar:?} at {at}"
            );
        }
    }
    // Isolation ended: the tag goes.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert!(!header_words(&mut setup, 2).contains(&ISOLATED_TAG.to_owned()));
    assert!(painted_at(&mut setup, "sidebar-isolated-2").is_none());
}

/// "isolated" never gives way at any width (owner's decision D9, 22
/// December 2026: "finde deine Idee gut"): in a header too narrow for the
/// word it stands as its sign, which says the word on hover, still first,
/// inside the header, with the name cut before it; where there is room it
/// is the word.
#[gpui::test]
fn in_a_very_narrow_header_isolated_is_a_sign_with_its_word_on_hover_and_never_gives_way(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("a very long title of a shell ".repeat(4).trim().to_owned()),
    });
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    let (mut signs, mut words) = (0, 0);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        let scale = pixels as f32 / 14.;
        for width in (300..=1800).rev().step_by(50) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let header = setup.header_bounds(2);
            // Below the padding of the header and the sign in its hairline
            // nothing fits at all.
            if f32::from(header.size.width) < 48. * scale {
                continue;
            }
            let tags = header_words(&mut setup, 2);
            let first = tags.first().cloned().unwrap_or_default();
            assert!(
                is_isolated_mark(&first),
                "the mark gave way at {at}: {tags:?}"
            );
            if first == ISOLATED_SIGN {
                signs += 1;
            } else {
                words += 1;
            }
            let chip = painted_at(&mut setup, "pane-tag-2-0")
                .unwrap_or_else(|| panic!("no mark in the header at {at}"));
            let slack = px(0.5);
            assert!(
                chip.left() >= header.left() - slack && chip.right() <= header.right() + slack,
                "{chip:?} in {header:?} at {at}"
            );
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(2))
            });
            if let Some(name) = name {
                assert!(name.right() <= chip.left() + px(1.), "{at}: over the name");
            }
        }
        // Wide again: the word.
        setup.cx.simulate_resize(size(px(1800.), px(700.)));
        redraw(&mut setup);
        assert_eq!(
            header_words(&mut setup, 2).first().map(String::as_str),
            Some(ISOLATED_TAG),
            "text size {pixels}"
        );
    }
    assert!(signs > 0, "no header was narrow enough for the sign");
    assert!(words > 0, "no header was wide enough for the word");
}

#[gpui::test]
fn a_pane_of_a_server_shows_server_and_isolated_in_its_header_and_row_at_sizes_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1800., 1200.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let tags = header_words(&mut setup, 3);
            // "isolated" may stand as its sign where the header is too
            // narrow for the word (owner's decision D9).
            assert_eq!(
                tags.first().map(String::as_str),
                Some(SERVER_TAG),
                "{tags:?} at {at}"
            );
            assert!(
                tags.get(1).is_some_and(|second| is_isolated_mark(second)),
                "{tags:?} at {at}"
            );
            let header = setup.header_bounds(3);
            for chip in ["pane-tag-3-0", "pane-tag-3-1"] {
                let drawn =
                    painted_at(&mut setup, chip).unwrap_or_else(|| panic!("no {chip} at {at}"));
                assert!(
                    drawn.left() >= header.left() - px(0.5)
                        && drawn.right() <= header.right() + px(0.5),
                    "{chip} {drawn:?} in {header:?} at {at}"
                );
            }
            let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
            for chip in ["sidebar-server-3", "sidebar-isolated-3"] {
                let drawn =
                    painted_at(&mut setup, chip).unwrap_or_else(|| panic!("no {chip} at {at}"));
                // Whole at every text size: the width of the sidebar at
                // first follows the text size (186 pixels at 14, 266 at 20).
                assert!(
                    drawn.left() >= sidebar.left() - px(0.5)
                        && drawn.right() <= sidebar.right() + px(0.5),
                    "{chip} {drawn:?} in {sidebar:?} at {at}"
                );
            }
        }
    }
}

/// The width the sidebar has at first at this text size.
fn first_width(pixels: u32) -> f32 {
    mimir_ui::theme::SIDEBAR_WIDTH * pixels as f32 / mimir_ui::theme::TEXT_SIZE
}

#[gpui::test]
fn the_width_of_the_sidebar_follows_the_text_size_until_the_user_drags_it(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    for pixels in [12, 14, 16, 18, 20, 14] {
        set_text_size_of(&mut setup, pixels);
        redraw(&mut setup);
        assert!(
            (f32::from(sidebar_width(&mut setup)) - first_width(pixels)).abs() < 1.,
            "text size {pixels}: {:?}",
            sidebar_width(&mut setup)
        );
    }
    // What a restart keeps says that it has its width at first.
    assert_eq!(
        layout_of(&mut setup).sidebar_width,
        mimir_ui::theme::SIDEBAR_WIDTH
    );

    // Dragged at 20, the user's width holds at every other size and over
    // a restart.
    set_text_size_of(&mut setup, 20);
    redraw(&mut setup);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x + px(30.), edge.y));
    setup.release(point(edge.x + px(30.), edge.y));
    let made = sidebar_width(&mut setup);
    assert!(near(made, px(first_width(20) + 30.)), "{made:?}");
    for pixels in [12, 14, 20] {
        set_text_size_of(&mut setup, pixels);
        redraw(&mut setup);
        assert!(near(sidebar_width(&mut setup), made), "text size {pixels}");
    }
    assert!(near(px(layout_of(&mut setup).sidebar_width), made));
}

#[gpui::test]
fn server_and_isolated_stand_whole_in_the_sidebar_at_its_least_width_at_every_text_size(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    setup.cx.simulate_resize(size(px(1600.), px(700.)));
    for pixels in [12, 14, 16, 18, 20] {
        set_text_size_of(&mut setup, pixels);
        redraw(&mut setup);
        // Dragged as far to the left as it goes.
        let edge = sidebar_edge(&mut setup);
        setup.press(edge);
        setup.drag_to(point(px(0.), edge.y));
        setup.release(point(px(0.), edge.y));
        redraw(&mut setup);
        let at = format!("text size {pixels}");
        let least = setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).least_width()
        });
        assert!(near(sidebar_width(&mut setup), px(least)), "{at}");
        // Narrower than at first, but never so narrow that a mark that
        // never gives way is cut.
        assert!(least < first_width(pixels), "{at}: {least}");
        let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
        for chip in ["sidebar-server-3", "sidebar-isolated-3"] {
            let drawn = painted_at(&mut setup, chip).unwrap_or_else(|| panic!("no {chip} at {at}"));
            assert!(
                drawn.left() >= sidebar.left() - px(0.5)
                    && drawn.right() <= sidebar.right() + px(0.5),
                "{chip} {drawn:?} in {sidebar:?} at {at}"
            );
        }
    }
    // Without such a mark the sidebar goes down to its least width of
    // before, at the default text size.
    assert_eq!(
        mimir_ui::sidebar::least_width_of(&[]),
        mimir_ui::theme::SIDEBAR_MIN_WIDTH
    );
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

#[test]
fn the_gone_panes_of_a_layout_are_those_of_this_machine_that_do_not_run() {
    let mut layout = layout_before_the_restart();
    layout.tree = Some(Node::Split {
        axis: Axis::Row,
        children: vec![
            Node::Pane("pane-3".to_owned()),
            Node::Pane("mimir-0123abcd-5f0c2a9e7b3d".to_owned()),
            Node::Pane("pane-1".to_owned()),
            Node::Pane("pane-2".to_owned()),
        ],
        shares: vec![0.25, 0.25, 0.25, 0.25],
    });
    layout.minimized = vec!["pane-7".to_owned()];
    // A session whose pane went while it was isolated is no pane.
    layout.isolated = vec!["pane-9".to_owned()];

    let gone = workspace::gone_after_restart(&layout, &["pane-2".to_owned()]);

    assert_eq!(
        gone,
        [
            workspace::Anew {
                session: "pane-1".to_owned(),
                directory: Some("/home/dev/work".to_owned()),
            },
            workspace::Anew {
                session: "pane-3".to_owned(),
                directory: None,
            },
            workspace::Anew {
                session: "pane-7".to_owned(),
                directory: None,
            },
        ]
    );
}

#[gpui::test]
fn a_pane_gone_with_the_machine_comes_back_in_its_place_and_directory_said_to_be_new(
    cx: &mut TestAppContext,
) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |_| {});

    // The session that runs is shown as always; the gone one is asked for
    // anew, in the directory of before.
    let asked = setup.core.take();
    assert_eq!(
        sessions_asked_for(&asked),
        [Some("pane-2".to_owned())],
        "{asked:?}"
    );
    assert!(
        asked.contains(&Request::ReopenPane {
            session: "pane-1".to_owned(),
            directory: Some("/home/dev/work".to_owned()),
            columns: 80,
            rows: 24,
        }),
        "{asked:?}"
    );
    setup.announce(1);
    setup.announce(2);

    // Pane 2 shows pane-1 again and stands at the left, where it stood.
    assert_eq!(setup.shape(), "[2 1]");
    assert_eq!(
        sessions_shape(&layout_of(&mut setup).tree),
        "[pane-1 pane-2]"
    );
    // It says that it is new, in its header, in the sidebar and in a line
    // that names where it starts; the other pane says nothing of the kind.
    let heading = heading_of(&mut setup, 2).expect("a heading");
    assert!(heading.contains("started anew"), "{heading}");
    assert!(label_of(&mut setup, 2).contains("started anew"));
    assert!(!heading_of(&mut setup, 1)
        .expect("a heading")
        .contains("started anew"));
    let words = restarted_words_of(&mut setup, 2).expect("the line is there");
    assert!(
        words.iter().any(|line| line == "/home/dev/work"),
        "{words:?}"
    );
    assert!(
        words.iter().any(|line| line.contains("no history")),
        "{words:?}"
    );
    assert_eq!(restarted_words_of(&mut setup, 1), None);
    // The directory stays remembered for it.
    assert_eq!(
        layout_of(&mut setup)
            .directories
            .get("pane-1")
            .map(String::as_str),
        Some("/home/dev/work")
    );
    // Nothing went wrong.
    assert_eq!(notice_of(&mut setup), None);

    // Used, it says nothing more about it. It stands at the left: the
    // keyboard goes there.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("l");
    assert!(setup.core.take().contains(&input(2, b"l")));
    assert_eq!(restarted_words_of(&mut setup, 2), None);
    assert!(!heading_of(&mut setup, 2)
        .expect("a heading")
        .contains("started anew"));
}

#[gpui::test]
fn the_line_of_a_pane_started_anew_takes_at_most_half_of_a_small_pane_and_keeps_its_title(
    cx: &mut TestAppContext,
) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |_| {});
    setup.announce(1);
    setup.announce(2);
    assert!(restarted_words_of(&mut setup, 2).is_some());
    for (width, height) in [(640., 400.), (500., 320.)] {
        setup.cx.simulate_resize(gpui::size(px(width), px(height)));
        redraw(&mut setup);
        let pane = setup.pane_bounds(2);
        let line = setup
            .cx
            .debug_bounds("pane-restarted-2")
            .expect("the line is shown");
        assert!(
            f32::from(line.size.height) <= f32::from(pane.size.height) / 2. + 1.,
            "{width}x{height}: {line:?} in {pane:?}"
        );
        // Its title stands at its top, whole.
        let title = setup
            .cx
            .debug_bounds("pane-restarted-title-2")
            .expect("the title is shown");
        assert!(
            title.top() >= line.top() && title.bottom() <= line.bottom() + px(0.5),
            "{width}x{height}: {title:?} in {line:?}"
        );
    }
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

#[gpui::test]
fn the_line_of_a_pane_started_anew_moves_nothing_of_the_terminal_when_it_goes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |_| {});
    setup.announce(1);
    setup.announce(2);
    redraw(&mut setup);
    assert!(restarted_words_of(&mut setup, 2).is_some());
    // The two panes stand side by side and are as high as each other: the
    // line takes no row from the terminal of the pane started anew.
    let before = rows_told(&setup, 2).expect("the pane told its size");
    assert_eq!(Some(before), rows_told(&setup, 1));
    // It lies over the lower part of the terminal, inside the pane.
    let pane = setup.pane_bounds(2);
    let line = setup
        .cx
        .debug_bounds("pane-restarted-2")
        .expect("the line is shown");
    assert!(
        (f32::from(line.bottom()) - f32::from(pane.bottom())).abs() <= 1.
            && line.top() > pane.top(),
        "{line:?} in {pane:?}"
    );

    // The first key: the line goes, and the terminal keeps its rows.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("l");
    redraw(&mut setup);
    assert_eq!(restarted_words_of(&mut setup, 2), None);
    assert!(setup.cx.debug_bounds("pane-restarted-2").is_none());
    assert_eq!(rows_told(&setup, 2), Some(before));
}

#[gpui::test]
fn a_directory_that_is_gone_is_said_and_the_pane_starts_at_home(cx: &mut TestAppContext) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |core| {
        core.reopen_at_home.set(true)
    });
    setup.announce(1);
    setup.announce(2);

    let words = restarted_words_of(&mut setup, 2).expect("the line is there");
    assert!(
        words.iter().any(|line| line.contains("home directory")),
        "{words:?}"
    );
    // The directory that is gone is named, so that the user knows which.
    assert!(
        words.iter().any(|line| line == "/home/dev/work"),
        "{words:?}"
    );
    assert!(!words
        .iter()
        .any(|line| line.contains("starts in the directory of before")));
}

#[gpui::test]
fn a_pane_that_was_isolated_comes_back_anew_isolated_before_anybody_can_ask(
    cx: &mut TestAppContext,
) {
    let layout = mimir_ui::layout::Layout {
        isolated: vec!["pane-2".to_owned()],
        ..layout_before_the_restart()
    };

    // Nothing runs any more.
    let mut setup = open_after_restart(cx, &[], layout, |_| {});

    // Both are asked for anew, and no pane in a session of its own besides.
    let asked = setup.core.take();
    assert_eq!(sessions_asked_for(&asked), Vec::<Option<String>>::new());
    let anew: Vec<&str> = asked
        .iter()
        .filter_map(|request| match request {
            Request::ReopenPane { session, .. } => Some(session.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(anew, ["pane-1", "pane-2"]);
    // Known from the answer of the core, before the pane is even shown.
    assert_eq!(isolated(&mut setup), [2]);
    setup.announce(1);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(setup.shape(), "[1 2]");
    // A new pane after them gets a name no session had.
    // (`split_right` would take the requests away before they are read.)
    setup.cx.dispatch_action(SplitRight);
    setup.announce(3);
    assert!(sessions_asked_for(&setup.core.take()).contains(&Some("pane-3".to_owned())));
}

#[gpui::test]
fn a_session_that_was_there_after_all_is_not_said_to_be_new(cx: &mut TestAppContext) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |core| {
        core.reopen_found.set(true)
    });
    setup.announce(1);
    setup.announce(2);

    assert_eq!(restarted_words_of(&mut setup, 2), None);
    assert!(!heading_of(&mut setup, 2)
        .expect("a heading")
        .contains("started anew"));
    assert_eq!(setup.shape(), "[2 1]");
}

#[gpui::test]
fn where_the_shell_of_a_session_of_this_machine_works_is_kept_and_told_to_no_client(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    *setup.core.directories.borrow_mut() = vec![
        mimir_proto::SessionDirectory {
            pane: PaneId(1),
            session: "pane-1".to_owned(),
            directory: "/srv/work".to_owned(),
        },
        // Not the session pane 1 shows.
        mimir_proto::SessionDirectory {
            pane: PaneId(1),
            session: "pane-9".to_owned(),
            directory: "/srv/other".to_owned(),
        },
    ];

    wait(&mut setup, std::time::Duration::from_secs(11));

    let known = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.session_directory("pane-1").map(str::to_owned)
    });
    assert_eq!(known.as_deref(), Some("/srv/work"));
    assert_eq!(
        layout_of(&mut setup).directories,
        std::collections::BTreeMap::from([("pane-1".to_owned(), "/srv/work".to_owned())])
    );
    // A directory that is no absolute path is not taken; the one known
    // stays.
    *setup.core.directories.borrow_mut() = vec![mimir_proto::SessionDirectory {
        pane: PaneId(1),
        session: "pane-1".to_owned(),
        directory: "relative".to_owned(),
    }];
    wait(&mut setup, std::time::Duration::from_secs(11));
    assert_eq!(
        layout_of(&mut setup)
            .directories
            .get("pane-1")
            .map(String::as_str),
        Some("/srv/work")
    );
    // No client is told where it works.
    let listed = carry(&mut setup, Tool::ListPanes {});
    assert!(!format!("{listed:?}").contains("/srv/work"), "{listed:?}");
}

#[gpui::test]
fn a_session_of_this_machine_without_a_pane_says_what_runs_in_it_and_since_when(
    cx: &mut TestAppContext,
) {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    *core.here.borrow_mut() = vec!["pane-1".to_owned(), "pane-2".to_owned()];
    *core.about.borrow_mut() = vec![SessionOnHost {
        session: "pane-2".to_owned(),
        program: Some("claude".to_owned()),
        // Five minutes short of four hours.
        age_seconds: Some(4 * 3_600 - 300),
        directory: None,
        attached: false,
    }];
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

    assert_eq!(here_without_pane(&mut setup), ["pane-2"]);
    let said = session_text_of(&mut setup, "", "pane-2");
    assert!(said.contains("claude"), "{said}");
    assert!(said.contains("3 h"), "{said}");

    // The age counts on with the clock of the window; this machine is not
    // asked again for it.
    let asked = setup.core.here_questions.get();
    wait(&mut setup, std::time::Duration::from_secs(600));
    let said = session_text_of(&mut setup, "", "pane-2");
    assert!(said.contains("4 h"), "{said}");
    assert_eq!(setup.core.here_questions.get(), asked);

    // A client is told the names, nothing of what runs there.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: mimir_proto::control::THIS_MACHINE.to_owned(),
        },
    );
    assert!(!format!("{carried:?}").contains("claude"), "{carried:?}");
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

#[gpui::test]
fn a_pane_whose_shell_started_with_own_or_clean_settings_says_so_quietly_in_its_header(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::SshShell;
    for (shell, word) in [
        (SshShell::Own, "own shell"),
        (SshShell::Clean, "clean shell"),
    ] {
        let mut setup = open_two(cx);
        connect_to(&mut setup, build_box_with(shell));
        // Before the host said that the shell is there, nothing is said.
        assert!(!header_words(&mut setup, 3).iter().any(|tag| tag == word));

        in_a_new_session(&mut setup);

        let tags = header_tags_of(&mut setup, 3);
        let tag = tags
            .iter()
            .find(|(text, _)| text == word)
            .unwrap_or_else(|| panic!("{word} in {tags:?}"));
        assert_eq!(tag.1, mimir_ui::tags::TagLook::Quiet);
        // It is the header's: the row of the sidebar does not carry it.
        assert!(!row_tags(&mut setup, 3).iter().any(|tag| tag == word));
        // A pane of this machine has none.
        assert!(header_words(&mut setup, 1).is_empty());
    }

    // The host's own start says nothing, in a session or without one.
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(SshShell::Host));
    in_a_new_session(&mut setup);
    assert!(!header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell" || tag == "clean shell"));
}

#[gpui::test]
fn a_shell_without_a_session_says_how_it_started_too(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(mimir_proto::ssh::SshShell::Own));

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });
    // Room for every tag beside the name in a third of the window.
    setup.cx.simulate_resize(size(px(2400.), px(700.)));
    redraw(&mut setup);

    assert!(header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell"));
}

#[gpui::test]
fn a_session_taken_up_says_nothing_of_its_shell_and_a_changed_profile_changes_no_tag(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::SshShell;
    // A session that was there keeps the shell it had: Mimir does not know
    // how that one started.
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(SshShell::Own));
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: true,
    });
    assert!(!header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell"));

    // What counts is how the shell started: a profile changed afterwards
    // changes nothing at the pane.
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(SshShell::Own));
    in_a_new_session(&mut setup);
    assert!(header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell"));
    *setup.core.profiles.borrow_mut() = vec![build_box_with(SshShell::Clean)];
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    let words = header_words(&mut setup, 3);
    assert!(words.iter().any(|tag| tag == "own shell"), "{words:?}");
    assert!(!words.iter().any(|tag| tag == "clean shell"), "{words:?}");

    // A pane that goes takes its tag along.
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert!(header_words(&mut setup, 3).is_empty());
}

#[gpui::test]
fn the_shell_tag_gives_way_before_server_and_the_name_at_text_sizes_12_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to(
        &mut setup,
        SshProfile {
            shell: mimir_proto::ssh::SshShell::Own,
            ..mail_server()
        },
    );
    in_a_new_session(&mut setup);
    assert_eq!(isolated(&mut setup), [3]);

    for pixels in [12, 20] {
        let text = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.set_text_size(text, window, cx)
            });
        // Room for every tag beside the name in a third of the window.
        setup.cx.simulate_resize(size(px(4000.), px(700.)));
        redraw(&mut setup);
        let wanted = header_words(&mut setup, 3);
        assert_eq!(
            wanted.first().map(String::as_str),
            Some(SERVER_TAG),
            "text size {pixels}"
        );
        assert_eq!(
            wanted.last().map(String::as_str),
            Some("own shell"),
            "text size {pixels}"
        );

        let mut server_alone = false;
        // Down to where the header of a third of the window still has room
        // for "Server" and "isolated", which never give way (its own test
        // goes narrower: `server_never_gives_way_in_a_narrow_header_...`).
        // Below this the header is narrower than both tags at this size
        // (at size 20 both take 196 pixels). Not down to 600 pixels, as
        // this test once went (docs/BLOCKED.md, "Kennzeichen, die nie
        // weichen, in einer schmalen Kopfzeile"): at 600 pixels a third of
        // the room beside the sidebar is about 110 pixels at size 20 and
        // 147 at size 12, and a header cannot be wider than its pane; the
        // two tags take 196 and 118 pixels. Mimir does not shorten a word
        // and keeps no least width of a pane. Since the sidebar at first
        // follows the text size (266 pixels at 20), the header at size 20
        // has 80 pixels less to share than before: 1120, not 1040.
        let lowest = if pixels > 14 { 1120 } else { 720 };
        for width in (lowest..=4000).rev().step_by(20) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            // "isolated" as its sign where the header is very narrow (D9)
            // counts as the word.
            let shown: Vec<String> = header_words(&mut setup, 3)
                .into_iter()
                .map(|tag| {
                    if tag == "⊘" {
                        ISOLATED_TAG.to_owned()
                    } else {
                        tag
                    }
                })
                .collect();
            let at = format!("{width} px, text size {pixels}");
            // Whole tags from the front: the shell goes before "Server"
            // and every tag before it.
            assert!(wanted.starts_with(&shown), "{shown:?} at {at}");
            server_alone |= !shown.is_empty() && !shown.iter().any(|tag| tag == "own shell");
            // The header says "isolated" at every width, with the tag that
            // never gives way, right after "Server": as the word, or where
            // the name would have less than four cells as its sign with
            // the word on hover (owner's decision D9, docs/BLOCKED.md).
            assert!(
                matches!(shown.get(1).map(String::as_str), Some(ISOLATED_TAG | "⊘")),
                "{shown:?} at {at}"
            );
            // Drawn as counted, inside the header.
            let header = setup.header_bounds(3);
            const CHIPS: [&str; 6] = [
                "pane-tag-3-0",
                "pane-tag-3-1",
                "pane-tag-3-2",
                "pane-tag-3-3",
                "pane-tag-3-4",
                "pane-tag-3-5",
            ];
            for (place, chip) in CHIPS.into_iter().enumerate() {
                let drawn = setup.cx.debug_bounds(chip);
                assert_eq!(drawn.is_some(), place < shown.len(), "{chip} at {at}");
                if let Some(drawn) = drawn {
                    assert!(drawn.left() >= header.left() - px(0.5), "{chip} at {at}");
                    assert!(
                        drawn.right() <= header.right() + px(0.5),
                        "{chip} at {at}: {drawn:?} in {header:?}"
                    );
                }
            }
        }
        assert!(
            server_alone,
            "at some width \"Server\" stands and the shell has given way, text size {pixels}"
        );
    }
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

#[gpui::test]
fn a_connection_test_that_logs_in_closes_its_pane_and_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let asked = test_build_box(&mut setup);
    assert!(asks_for_a_test(&asked), "{asked:?}");
    // Only the test: no pane with a shell or a session.
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::OpenSshPane { .. })),
        "{asked:?}"
    );
    setup.announce(3);
    assert!(tests_connection(&mut setup, 3));
    // The pane is shown: what ssh asks is answered there.
    assert!(!ssh_shown(&mut setup));
    assert!(setup.pane_bounds(3).size.width > px(0.));

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(0),
    });

    // The login is done: the pane goes, and the window says so.
    assert!(setup
        .core
        .take()
        .contains(&Request::ClosePane { pane: PaneId(3) }));
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(!says_a_failure(&mut setup));
    assert!(!tests_connection(&mut setup, 3));
}

#[gpui::test]
fn a_connection_test_that_fails_keeps_its_pane_and_says_why(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    test_build_box(&mut setup);
    setup.announce(3);
    let failure = ConnectFailure::LoginRefused {
        methods: vec![AuthMethod::PublicKey],
        way: SshAuth::Key,
    };
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"dev@10.0.0.5: Permission denied (publickey).\r\n".to_vec(),
    });
    setup.event(Event::PaneUnreached {
        pane: PaneId(3),
        failure: failure.clone(),
    });
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    // The pane stays with the words of ssh and Mimir's line in it.
    assert!(!setup
        .core
        .take()
        .contains(&Request::ClosePane { pane: PaneId(3) }));
    assert!(setup.pane_bounds(3).size.width > px(0.));
    assert!(setup.row(3, 0).contains("Permission denied"));
    // The window says that the test failed, in Mimir's words.
    let said = notice_of(&mut setup).expect("the user is told");
    let what = mimir_ui::connect_failure::words(&failure, "en").what;
    assert!(said.contains("Build box") && said.contains(&what), "{said}");
    assert!(says_a_failure(&mut setup));
}

#[gpui::test]
fn the_question_about_other_keys_is_answered_in_the_pane_and_the_test_names_the_key(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    test_build_box(&mut setup);
    setup.announce(3);
    setup.event(Event::PaneUnreached {
        pane: PaneId(3),
        failure: ConnectFailure::OtherKeys {
            offered: vec!["/home/dev/.ssh/id_work".to_owned()],
            blocked: None,
        },
    });
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Lost,
    });
    // The question stands in the pane instead of Mimir's line.
    assert!(painted_at(&mut setup, "keys-question").is_some());
    assert!(painted_at(&mut setup, "pane-unreached-3").is_none());
    setup.core.take();

    // "Always so", then "As OpenSSH is set up": kept with the profile,
    // and a new test logs in that way; the pane that asked goes.
    let always = painted_at(&mut setup, "keys-always").expect("always");
    setup.cx.simulate_click(always.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let answer = painted_at(&mut setup, "keys-answer-as-configured").expect("the answer");
    setup.cx.simulate_click(answer.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let asked = setup.core.take();
    assert!(
        asked.iter().any(|request| matches!(
            request,
            Request::SaveProfile { profile }
                if profile.id == build_box().id
                    && profile.other_keys == Some(OtherKeysAnswer::AsConfigured)
        )),
        "{asked:?}"
    );
    assert!(
        asked.iter().any(|request| matches!(
            request,
            Request::AnswerOtherKeys {
                pane: PaneId(3),
                answer: OtherKeysAnswer::AsConfigured,
                test: true,
                ..
            }
        )),
        "{asked:?}"
    );
    assert!(
        asked.contains(&Request::ClosePane { pane: PaneId(3) }),
        "{asked:?}"
    );

    // The new test pane logs in with another key: the pane and the test
    // say which, never that the chosen key was used.
    let pane = setup.core.panes_opened.get();
    setup.announce(pane);
    assert!(tests_connection(&mut setup, pane));
    let key = AcceptedKey::Key {
        fingerprint: "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s".to_owned(),
        path: Some("/home/dev/.ssh/id_work".to_owned()),
        chosen: false,
    };
    setup.event(Event::PaneLoggedIn {
        pane: PaneId(pane),
        key: key.clone(),
    });
    let line = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.logged_in_words(PaneId(pane))
        })
        .expect("the pane says which key");
    assert!(line.contains("/home/dev/.ssh/id_work"), "{line}");
    setup.event(Event::PaneExited {
        pane: PaneId(pane),
        exit: Exit::Code(0),
    });
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(
        said.contains(&mimir_ui::connect_failure::accepted_words(&key, "en")),
        "{said}"
    );
}

#[gpui::test]
fn a_connection_test_where_a_connection_stands_says_so_and_opens_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.connection_stands.set(true);

    let asked = test_build_box(&mut setup);

    assert!(asks_for_a_test(&asked), "{asked:?}");
    assert_eq!(setup.core.panes_opened.get(), 2);
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn switching_a_profile_to_a_key_offers_the_connection_test(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());
    connect_to_build_box(&mut setup);
    insert_public_key(&mut setup, 3);
    let into = painted_at(&mut setup, "key-picker-into-pane-0").expect("into the pane");
    setup.cx.simulate_click(into.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let switch = painted_at(&mut setup, "key-picker-switch").expect("the offer to switch");
    setup.cx.simulate_click(switch.center(), Modifiers::none());
    setup.cx.run_until_parked();
    // Nothing is tested before the user asks: the key may not be on the
    // host yet.
    assert!(!asks_for_a_test(&setup.core.take()));
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .connection_test_offered()
            .map(str::to_owned)),
        Some(build_box().id)
    );

    let test = painted_at(&mut setup, "connection-test-offer-test").expect("the offer to test");
    setup.cx.simulate_click(test.center(), Modifiers::none());
    setup.cx.run_until_parked();

    assert!(asks_for_a_test(&setup.core.take()));
    assert!(painted_at(&mut setup, "connection-test-offer").is_none());
}

#[gpui::test]
fn the_offer_to_switch_names_key_and_profile_and_the_test_waits_for_the_host(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());
    connect_to_build_box(&mut setup);
    insert_public_key(&mut setup, 3);
    let into = painted_at(&mut setup, "key-picker-into-pane-0").expect("into the pane");
    setup.cx.simulate_click(into.center(), Modifiers::none());
    setup.cx.run_until_parked();

    // Which key, for which profile.
    let offer = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.key_switch_offer());
    assert_eq!(offer.as_deref(), Some("Use Laptop for Build box"));

    let switch = painted_at(&mut setup, "key-picker-switch").expect("the offer to switch");
    setup.cx.simulate_click(switch.center(), Modifiers::none());
    setup.cx.run_until_parked();

    // What was switched, and that the test comes once the command ran on
    // the host; nothing points to where the button is.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(
        said.contains("Build box") && said.contains("Laptop"),
        "{said}"
    );
    assert!(said.contains("“Test connection”"), "{said}");
    assert!(said.contains("on the host"), "{said}");
    assert!(!said.contains("below"), "{said}");
}

#[test]
fn switching_a_profile_to_a_key_is_said_with_both_names_in_both_languages() {
    use mimir_ui::workspace::{switch_offer_words, switched_words};
    assert_eq!(
        switch_offer_words("laptop", "Agent VM", "en"),
        "Use laptop for Agent VM"
    );
    assert_eq!(
        switch_offer_words("laptop", "Agent VM", "de"),
        "laptop für Agent VM verwenden"
    );
    for (locale, below) in [("en", "below"), ("de", "unten")] {
        let said = switched_words("laptop", "Agent VM", locale);
        assert!(
            said.contains("laptop") && said.contains("Agent VM"),
            "{said}"
        );
        // The button by its own words, and no place it would be in.
        assert!(
            said.contains(&mimir_ui::text("ssh.test", locale)),
            "{locale}: {said}"
        );
        assert!(!said.contains(below), "{locale}: {said}");
    }
}

// The known hosts of the old Mimir (docs/SPEC.md, "Bekannte Hosts der
// Go-Version"): taken over with the profiles, said with them.

#[gpui::test]
fn taking_over_from_the_old_mimir_says_which_known_hosts_were_taken_and_which_clash(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    *setup.core.old_known_hosts.borrow_mut() = Some(Response::KnownHostsImported {
        taken: vec!["[10.0.0.6]:2222".to_owned(), "build.example.org".to_owned()],
        taken_hashed: 1,
        known: 4,
        conflicts: vec!["old.example.org".to_owned()],
        conflicts_hashed: 0,
        markers: 1,
        skipped: 2,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();

    press(&mut setup, "ssh-import");

    let asked = setup.core.take();
    assert!(asked.contains(&Request::ImportGoProfiles {}), "{asked:?}");
    assert!(asked.contains(&Request::ImportGoKnownHosts {}), "{asked:?}");
    let said = notice_of(&mut setup).expect("the user is told");
    // What became of the profiles, then of the known hosts: the hosts by
    // their names, and the one with another key named on its own.
    let profiles = said.find('1').expect("the profiles are counted");
    let hosts = said.find("build.example.org").expect("the hosts are named");
    assert!(profiles < hosts, "{said}");
    for name in ["[10.0.0.6]:2222", "old.example.org"] {
        assert!(said.contains(name), "{said}");
    }
    // Three taken (two named, one hashed), four known.
    for number in ["3", "4"] {
        assert!(said.contains(number), "{said}");
    }
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_long_list_of_known_hosts_is_cut_and_the_rest_counted(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let taken: Vec<String> = (1..=20)
        .map(|n| format!("host{n:02}.example.org"))
        .collect();
    *setup.core.old_known_hosts.borrow_mut() = Some(Response::KnownHostsImported {
        taken,
        taken_hashed: 0,
        known: 0,
        conflicts: Vec::new(),
        conflicts_hashed: 0,
        markers: 0,
        skipped: 0,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("host12.example.org"), "{said}");
    assert!(!said.contains("host13.example.org"), "{said}");
    assert!(said.contains('8'), "{said}");
}

#[gpui::test]
fn taking_over_says_only_what_is_not_zero_in_the_singular_or_plural(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // One profile taken over; the fake core counts one known and two that
    // are no profiles. Of the known hosts one line without an entry, and
    // nothing else.
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    *setup.core.old_known_hosts.borrow_mut() = Some(Response::KnownHostsImported {
        taken: Vec::new(),
        taken_hashed: 0,
        known: 0,
        conflicts: Vec::new(),
        conflicts_hashed: 0,
        markers: 0,
        skipped: 1,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    let said = notice_of(&mut setup).expect("the user is told");
    assert_eq!(
        said,
        "From the old Mimir: 1 profile taken over, 1 profile here already, \
         2 profiles not usable. Known hosts of the old Mimir: 1 line without a usable entry."
    );
    assert!(!says_a_failure(&mut setup));
}

// Seals over rights entries (`docs/SPEC.md`, "Siegel über Einträge, die
// Rechte geben oder etwas verbergen").

/// A pane a seal keeps back until the vault is open carries a mark of its
/// own, in the header and in the sidebar: not "isolated", which is the
/// user's own, and in a dashed hairline. Opening the vault (the gate says
/// so in the next state) takes the mark away at once, and the pane was
/// never isolated as the user's isolation, so nothing of that is written.
#[gpui::test]
fn a_pane_a_seal_keeps_back_is_marked_apart_from_the_users_isolation(cx: &mut TestAppContext) {
    use mimir_core::seal::SealState;
    use mimir_ui::tags::TagLook;
    let mut setup = open_two(cx);
    let locked = mimir_ui::ai_page::AiState {
        seals: Some(SealState::Locked),
        withheld_panes: [2].into_iter().collect(),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(locked, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();

    let withheld = "locked until vault".to_owned();
    let isolated_word = "isolated".to_owned();
    let header = header_tags_of(&mut setup, 2);
    assert!(
        header
            .iter()
            .any(|(text, look)| *text == withheld && *look == TagLook::Withheld),
        "{header:?}"
    );
    assert!(
        !header.iter().any(|(text, _)| *text == isolated_word),
        "{header:?}"
    );
    assert!(!header_tags_of(&mut setup, 1)
        .iter()
        .any(|(text, _)| *text == withheld));
    let sidebar = sidebar_tags_of(&mut setup, 2);
    assert!(sidebar.contains(&withheld), "{sidebar:?}");
    assert_eq!(
        isolated(&mut setup),
        Vec::<u64>::new(),
        "no isolation of the user's"
    );

    // The vault opened: the gate says the pane is free.
    let open = mimir_ui::ai_page::AiState {
        seals: Some(SealState::Open {
            rollback_checked: true,
        }),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(open, 1_766_160_001_000, cx)
    });
    setup.cx.run_until_parked();
    assert!(!header_tags_of(&mut setup, 2)
        .iter()
        .any(|(text, _)| *text == withheld));
    assert!(!sidebar_tags_of(&mut setup, 2).contains(&withheld));
}

/// While the vault is locked no rule can be kept with its seal: the
/// question does not offer "always".
#[gpui::test]
fn while_the_vault_is_locked_the_question_offers_no_always(cx: &mut TestAppContext) {
    use mimir_core::access::{Check, Offer};
    use mimir_core::seal::SealState;
    let mut setup = open_two(cx);
    let locked = mimir_ui::ai_page::AiState {
        seals: Some(SealState::Locked),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(locked, 1_766_160_000_000, cx)
    });
    let check = Check {
        words: command_words("git status"),
        ..Check::default()
    };
    let _verdict = ask_with_check(
        &mut setup,
        1,
        Tool::RunCommand {
            pane: 1,
            command: "git status -s".into(),
        },
        check,
        Offer::Command,
    );
    assert!(question(&mut setup).is_some(), "the window asks");
    assert!(setup.cx.debug_bounds("ai-question-pane").is_some());
    assert!(setup.cx.debug_bounds("ai-question-always").is_none());
}

/// Finding M9 of the third review: the page "Verlauf" kept the entries of
/// a record sealed with the vault after the vault was locked, and what
/// "Copy the list" put on the clipboard stayed there. Now a lock empties
/// the page at once (it reads again, and the core says the record is
/// locked), and the clipboard if it still holds what was copied from the
/// sealed record.
#[gpui::test]
fn a_lock_of_the_vault_empties_the_record_page_and_what_it_put_on_the_clipboard(
    cx: &mut TestAppContext,
) {
    use mimir_ui::record_page::{RecordSeal, RecordState};
    let mut setup = open_two(cx);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.show_record_for_test(Some(PaneId(1)), None, window, cx)
        });
    setup.cx.run_until_parked();
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.record_page().cloned())
        .expect("the page Verlauf");
    // What the core gave while the vault was open: a record sealed with it.
    page.update(setup.cx, |page, cx| {
        let mut state = RecordState::empty(page.state().of.clone());
        state.entries = vec![mimir_proto::RecordEntry {
            time: 1_000,
            pane: 1,
            event: "PostToolUse".to_owned(),
            tool: Some("Bash".to_owned()),
            subject: Some("cat notes.txt".to_owned()),
            ok: Some(true),
            ..mimir_proto::RecordEntry::default()
        }];
        state.seal = RecordSeal {
            vault: true,
            sealing: true,
            ..RecordSeal::default()
        };
        page.set_state(state, cx);
    });
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            assert!(workspace.press_on_record_for_test("copy", window, cx));
        });
    setup.cx.run_until_parked();
    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        copied.as_deref().is_some_and(|text| !text.is_empty()),
        "{copied:?}"
    );

    setup.event(Event::VaultLocked {
        why: mimir_proto::VaultLockReason::Idle,
    });
    let state = page.read_with(setup.cx, |page, _| page.state().clone());
    assert!(
        state.entries.is_empty(),
        "the entries stayed after the lock"
    );
    assert!(page.read_with(setup.cx, |page, _| page.copy_text().is_empty()));
    // An emptied clipboard reads as no text at all in GPUI's test platform.
    let left = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        left.as_deref().is_none_or(str::is_empty),
        "the copied record stayed: {left:?}"
    );

    // Something the user copied since is left alone at the next lock.
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("mine".to_owned()));
    setup.event(Event::VaultLocked {
        why: mimir_proto::VaultLockReason::Idle,
    });
    let left = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(left.as_deref(), Some("mine"));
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

/// M5: the second pane of a held session in a run is held as the first
/// was.
///
/// On the old code the window let go of the session at its first pane: a
/// pane that showed it again after that one was closed reached clients
/// without its entry's seal.
#[gpui::test]
fn every_pane_of_a_held_session_is_held_not_only_the_first(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.hold_sessions(
            [(WITHOUT_PANE.to_owned(), HELD_ENTRY.to_owned())]
                .into_iter()
                .collect(),
        )
    });
    let events = told(&mut setup);
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
    };

    choose_in_sidebar(&mut setup, chosen.clone());
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(4) });
    choose_in_sidebar(&mut setup, chosen);
    setup.announce(5);

    assert_eq!(
        held_events(&events),
        [(4, HELD_ENTRY.to_owned()), (5, HELD_ENTRY.to_owned())]
    );
}

/// M5: a held session without a pane is kept from clients while its entry
/// does not carry its seal, and reaches them the moment it does.
///
/// On the old code a held session without a pane stayed kept from clients
/// for the whole run while there was a vault, its seal or not.
#[gpui::test]
fn a_held_session_without_a_pane_reaches_clients_once_its_entry_carries_its_seal(
    cx: &mut TestAppContext,
) {
    let mut setup = with_a_session_without_a_pane(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.hold_sessions(
            [(WITHOUT_PANE.to_owned(), HELD_ENTRY.to_owned())]
                .into_iter()
                .collect(),
        )
    });
    let list = Tool::ListHostSessions {
        profile: build_box().id,
    };

    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(the_vault_open(&[]), 1_766_160_000_000, cx)
    });
    assert_eq!(
        carry(&mut setup, list.clone()),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: Vec::new(),
        })
    );

    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(the_vault_open(&[HELD_ENTRY]), 1_766_160_001_000, cx)
    });
    assert_eq!(
        carry(&mut setup, list),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );
}

/// M6: a session a seal keeps isolated while its entry is gone is kept
/// from clients, and a pane that shows it is isolated; while the seals
/// were not read in this run, no session without a pane reaches clients.
///
/// On the old code a session without an entry and without a mark of the
/// layout counted as reachable: deleting the entry lifted its isolation.
#[gpui::test]
fn a_session_its_seal_keeps_isolated_is_kept_from_clients_and_its_pane_isolated(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::IsolatedBySeal;
    let mut setup = with_a_session_without_a_pane(cx);
    let list = Tool::ListHostSessions {
        profile: build_box().id,
    };
    let none = Ok(Carried::HostSessions {
        connected: true,
        sessions: Vec::new(),
    });

    // Nothing kept by a seal: the session reaches clients. Without this
    // the checks below could pass for any other reason.
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(the_vault_open(&[]), 1_766_159_999_000, cx)
    });
    assert_eq!(
        carry(&mut setup, list.clone()),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );

    let sealed = mimir_ui::ai_page::AiState {
        isolated_by_seal: IsolatedBySeal::Known([WITHOUT_PANE.to_owned()].into_iter().collect()),
        ..the_vault_open(&[])
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(sealed, 1_766_160_000_000, cx)
    });
    assert_eq!(carry(&mut setup, list.clone()), none);

    // Locked since the start: which session a seal keeps cannot be told.
    let unknown = mimir_ui::ai_page::AiState {
        seals: Some(mimir_core::seal::SealState::Locked),
        isolated_by_seal: IsolatedBySeal::Unknown,
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(unknown, 1_766_160_001_000, cx)
    });
    assert_eq!(carry(&mut setup, list), none);

    // The vault opens: a pane the user opens for it is isolated.
    let sealed = mimir_ui::ai_page::AiState {
        isolated_by_seal: IsolatedBySeal::Known([WITHOUT_PANE.to_owned()].into_iter().collect()),
        ..the_vault_open(&[])
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(sealed, 1_766_160_002_000, cx)
    });
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionOpenRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );
    setup.announce(4);
    assert!(isolated(&mut setup).contains(&4));
}
