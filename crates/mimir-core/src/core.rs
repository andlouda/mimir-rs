//! The core: owns the panes and answers the requests of its clients.

use std::collections::HashMap;
use std::future::Future;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::Arc;

use mimir_proto::{ErrorCode, Event, Exit, HostCapabilities, PaneId, Request, Response};

use mimir_term::{Terminal, TerminalOptions, MAX_COLUMNS, MAX_SCREEN_LINES};
use tokio::sync::{mpsc, oneshot};

use crate::agent;
use crate::host::{Host, HostError, LocalHost, Session, SessionSpec};
use crate::host_sessions::{self, HostSessions};
use crate::pane::{self, Backend, Closing, Command, PaneHandle, Staged, Stages};
use crate::profiles::Profiles;
use crate::pty::{Kept, ProcessNumber, PtyEvent, PtySize};
use crate::secrets::{Secret, SecretError, SecretId, SecretSource, Vault, VaultState};
use crate::ssh::{quoted, SshClient, SshHost, MAX_UPLOAD, UPLOAD_DIRECTORY};
use mimir_proto::ssh::{SshProfile, SshShell};
use mimir_proto::{KeptSecret, SecretSlot, SecretText, UploadSource, VaultStatus};

/// Requests waiting for the core.
const REQUEST_QUEUE: usize = 256;
/// Events waiting for the client. While the queue is full the panes hold
/// their events back and stop reading from their programs.
const EVENT_QUEUE: usize = 256;
/// Longest text a single paste may have, in bytes.
const MAX_PASTE: usize = 8 << 20;

/// Settings of a core.
#[derive(Debug, Clone)]
pub struct CoreOptions {
    /// The program of a pane that is opened without a command.
    pub shell: PathBuf,
    /// Rows of history per pane.
    pub scrollback: usize,
    /// Where the environment of the programs differs from the one of this
    /// process: a variable with its value, or `None` to take it away.
    pub environment: Vec<(String, Option<String>)>,
    /// The tmux that keeps the sessions of panes opened with one.
    pub tmux: TmuxServer,
    /// Where the core keeps its data as single entries (SSH profiles
    /// first). Without it everything that needs stored data is refused.
    pub data: Option<PathBuf>,
    /// Where the user's private SSH keys are looked for, to offer them for
    /// a profile. Without it none are offered.
    pub ssh_directory: Option<PathBuf>,
    /// The home of the user on this machine: a path of a profile that
    /// starts with `~/` is below it.
    pub home: Option<PathBuf>,
    /// The directory of the vault of secrets. Without one the core keeps
    /// no secret and says so.
    pub vault: Option<PathBuf>,
    /// The file in which the Go version of Mimir kept its SSH profiles,
    /// for the import the user can ask for. Never written.
    pub go_profiles: Option<PathBuf>,
    /// The `ssh` program for the hosts of the profiles, with the place for
    /// the sockets of its shared connections. Without it no pane is opened
    /// on a host.
    pub ssh: Option<SshClient>,
}

/// Mimir's own tmux server: never the one the user works with.
#[derive(Debug, Clone)]
pub struct TmuxServer {
    /// The tmux to start.
    pub program: PathBuf,
    pub socket: TmuxSocket,
}

/// Which socket Mimir's tmux server listens on.
#[derive(Debug, Clone)]
pub enum TmuxSocket {
    /// A name in tmux's own directory (`tmux -L`).
    Name(String),
    /// A full path (`tmux -S`).
    Path(PathBuf),
}

impl Default for TmuxServer {
    fn default() -> Self {
        Self {
            program: PathBuf::from("tmux"),
            socket: TmuxSocket::Name("mimir".to_owned()),
        }
    }
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            shell: PathBuf::from("/bin/sh"),
            scrollback: 10_000,
            environment: Vec::new(),
            tmux: TmuxServer::default(),
            data: None,
            ssh_directory: None,
            home: None,
            go_profiles: None,
            vault: None,
            ssh: None,
        }
    }
}

impl CoreOptions {
    /// The settings for the user of this process: their login shell from
    /// `SHELL`, if that names a program by its full path.
    pub fn from_environment() -> Self {
        let shell = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|shell| shell.is_absolute() && shell.is_file());
        // The sockets of shared SSH connections live where the system keeps
        // what belongs to this login and goes with it.
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|runtime| runtime.is_absolute());
        Self {
            shell: shell.unwrap_or_else(|| PathBuf::from("/bin/sh")),
            ssh: runtime.map(|runtime| SshClient::for_user(runtime.join("mimir-rs").join("ssh"))),
            ..Self::default()
        }
    }
}

enum Envelope {
    Request(Request, oneshot::Sender<Response>),
    /// A profile was read from the disk for a pane on its host; the core
    /// goes on with it where it left the request.
    OpenOnHost {
        profile: Box<SshProfile>,
        /// A session of the profile that the pane takes up, and whether the
        /// core remembers it: one it remembers is made anew if the host
        /// has lost it, any other has to be there.
        session: Option<(String, bool)>,
        size: PtySize,
        reply: oneshot::Sender<Response>,
    },
    Stop(oneshot::Sender<()>),
}

/// A handle to the running core. The core runs until `stop` is called or
/// the last handle is dropped.
#[derive(Clone)]
pub struct Core {
    envelopes: mpsc::Sender<Envelope>,
}

impl Core {
    /// Starts the core on the current tokio runtime. The receiver gets all
    /// events; whoever holds it must keep reading.
    pub fn start(options: CoreOptions) -> (Self, mpsc::Receiver<Event>) {
        let host = LocalHost::new(
            options.shell.clone(),
            options.tmux.clone(),
            options.environment.clone(),
        );
        // With the home of the user the host can read below it: the
        // sessions of agents are kept there.
        let host = match &options.home {
            Some(home) => host.home(home.clone()),
            None => host,
        };
        Self::start_on(options, Arc::new(host))
    }

    /// Starts the core with the host its programs run on. Everything the
    /// core does on a machine, it asks of this host.
    pub fn start_on(options: CoreOptions, host: Arc<dyn Host>) -> (Self, mpsc::Receiver<Event>) {
        let (envelopes, receiver) = mpsc::channel(REQUEST_QUEUE);
        let (events, events_receiver) = mpsc::channel(EVENT_QUEUE);
        let state = State {
            back: envelopes.downgrade(),
            ssh_hosts: HashMap::new(),
            retired: Vec::new(),
            pane_hosts: HashMap::new(),
            profiles: Profiles::open(options.data.as_deref()),
            host_sessions: HostSessions::open(options.data.as_deref()),
            ssh_directory: options.ssh_directory.clone(),
            go_profiles: options.go_profiles.clone(),
            vault: options
                .vault
                .as_deref()
                .map(|directory| Arc::new(Vault::open(directory))),
            options,
            host,
            events,
            panes: HashMap::new(),
            remote_sessions: HashMap::new(),
            processes: HashMap::new(),
            sessions: HashMap::new(),
            next_pane: 1,
        };
        tokio::spawn(run(state, receiver));
        (Self { envelopes }, events_receiver)
    }

    /// Queues a request now and returns the future of its response, for
    /// clients that cannot wait, like a user interface. Requests sent this
    /// way reach the core in the order of the calls, whether or not anyone
    /// awaits the responses. If too many requests are waiting already, the
    /// response is an error.
    pub fn send(&self, request: Request) -> impl Future<Output = Response> + Send + 'static {
        let (reply, response) = oneshot::channel();
        let queued = self.envelopes.try_send(Envelope::Request(request, reply));
        async move {
            match queued {
                Ok(()) => response.await.unwrap_or_else(|_| stopped()),
                Err(mpsc::error::TrySendError::Full(_)) => {
                    error(ErrorCode::Busy, "the core has too many requests waiting")
                }
                Err(mpsc::error::TrySendError::Closed(_)) => stopped(),
            }
        }
    }

    /// Sends a request and waits for its response. Waits, too, while many
    /// requests are queued already.
    pub async fn request(&self, request: Request) -> Response {
        let (reply, response) = oneshot::channel();
        if self
            .envelopes
            .send(Envelope::Request(request, reply))
            .await
            .is_err()
        {
            return stopped();
        }
        response.await.unwrap_or_else(|_| stopped())
    }

    /// Ends all programs and returns when they are gone.
    pub async fn stop(self) {
        let (done, finished) = oneshot::channel();
        if self.envelopes.send(Envelope::Stop(done)).await.is_ok() {
            let _ = finished.await;
        }
    }
}

fn stopped() -> Response {
    error(ErrorCode::Stopped, "the core has stopped")
}

fn error(code: ErrorCode, message: impl Into<String>) -> Response {
    Response::Error {
        code,
        message: message.into(),
    }
}

struct State {
    options: CoreOptions,
    /// The way back into the core's own queue, for work that left it to
    /// read the disk. It does not keep the core alive.
    back: mpsc::WeakSender<Envelope>,
    /// The hosts that panes were opened on, by the id of their profile,
    /// each with the profile it was made from.
    ssh_hosts: HashMap<String, (SshProfile, Arc<SshHost>)>,
    /// Hosts whose profile has changed since. Their connections are ended
    /// with the others.
    retired: Vec<Arc<SshHost>>,
    /// The host of every pane that is not on this machine.
    pane_hosts: HashMap<PaneId, Arc<SshHost>>,
    /// The SSH profiles on disk.
    profiles: Profiles,
    /// The sessions on hosts that the next run opens again.
    host_sessions: HostSessions,
    ssh_directory: Option<PathBuf>,
    /// Where the profiles of the Go version would be.
    go_profiles: Option<PathBuf>,
    /// The vault of secrets, if the core has a place for one.
    vault: Option<Arc<Vault>>,
    /// The machine the programs run on.
    host: Arc<dyn Host>,
    events: mpsc::Sender<Event>,
    panes: HashMap<PaneId, PaneHandle>,
    /// The tmux sessions that panes of this core show, by pane.
    sessions: HashMap<PaneId, String>,
    /// The session on its host that the pane of an SSH profile was opened
    /// for, by pane. Whether the host keeps it is the host's to say.
    remote_sessions: HashMap<PaneId, String>,
    /// The program of every pane that the core started itself in a
    /// terminal of its own, by pane.
    processes: HashMap<PaneId, ProcessNumber>,
    next_pane: u64,
}

async fn run(mut state: State, mut envelopes: mpsc::Receiver<Envelope>) {
    let done = loop {
        match envelopes.recv().await {
            Some(Envelope::Request(request, reply)) => state.handle(request, reply),
            Some(Envelope::OpenOnHost {
                profile,
                session,
                size,
                reply,
            }) => {
                let _ = reply.send(state.open_on_host(*profile, session, size));
            }
            Some(Envelope::Stop(done)) => break Some(done),
            // The last handle is gone.
            None => break None,
        }
    };
    let closing: Vec<_> = state
        .panes
        .into_values()
        .map(|pane| {
            let (reply, closed) = oneshot::channel();
            // Programs in tmux sessions go on without this core.
            pane.close(Closing::Leave, reply);
            closed
        })
        .collect();
    for closed in closing {
        let _ = closed.await;
    }
    // No connection is left behind: what was shared ends with the core.
    // Programs in tmux sessions on a host do not hang on it.
    let hosts = state
        .ssh_hosts
        .into_values()
        .map(|(_, host)| host)
        .chain(state.retired);
    for host in hosts {
        host.disconnect().await;
    }
    if let Some(done) = done {
        let _ = done.send(());
    }
}

impl State {
    /// Answers a request, or hands it to the pane that answers it. Never
    /// waits, so that one pane cannot hold up the others.
    fn handle(&mut self, request: Request, reply: oneshot::Sender<Response>) {
        let (pane, command) = match request {
            Request::OpenPane {
                command,
                directory,
                session,
                columns,
                rows,
            } => {
                let _ = reply.send(self.open_pane(command, directory, session, columns, rows));
                return;
            }
            Request::UploadToPane { pane, source } => {
                self.upload_to_pane(pane, source, reply);
                return;
            }
            Request::ClosePane { pane } => {
                self.sessions.remove(&pane);
                self.remote_sessions.remove(&pane);
                self.processes.remove(&pane);
                self.pane_hosts.remove(&pane);
                match self.panes.remove(&pane) {
                    Some(handle) => handle.close(Closing::End, reply),
                    None => {
                        let _ = reply.send(unknown(pane));
                    }
                }
                return;
            }
            Request::Input { pane, bytes } => (pane, Command::Input { bytes, reply }),
            Request::Paste {
                pane,
                text,
                confirmed,
            } => {
                if text.len() > MAX_PASTE {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        format!("pasted text is longer than {MAX_PASTE} bytes"),
                    ));
                    return;
                }
                (
                    pane,
                    Command::Paste {
                        text,
                        confirmed,
                        reply,
                    },
                )
            }
            Request::Resize {
                pane,
                columns,
                rows,
                cell_width,
                cell_height,
            } => {
                if let Err(response) = check_size(columns, rows) {
                    let _ = reply.send(response);
                    return;
                }
                (
                    pane,
                    Command::Resize {
                        size: PtySize { columns, rows },
                        cell_size: (cell_width, cell_height),
                        reply,
                    },
                )
            }
            Request::ReadPane { pane, scope } => (pane, Command::Read { scope, reply }),
            Request::ListSessions {} => {
                // Asking the host takes a moment; the core does not wait.
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let sessions = host.sessions().await;
                    let _ = reply.send(Response::Sessions { sessions });
                });
                return;
            }
            Request::Host {} => {
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let can = host.capabilities().await;
                    let _ = reply.send(Response::Host {
                        name: host.name(),
                        capabilities: HostCapabilities {
                            resume: can.resume,
                            hooks: can.hooks,
                            read_files: can.read_files,
                            upload: can.upload,
                            run: can.run,
                        },
                    });
                });
                return;
            }
            Request::ListHostSessions {} => {
                let remembered = self.host_sessions.clone();
                answer_later(reply, move || Response::HostSessions {
                    sessions: remembered.list(),
                });
                return;
            }
            Request::ListSessionsOnHost { profile } => {
                // Only a host that a pane of this run has reached can be
                // asked: the core makes no connection behind the user.
                let host = self
                    .ssh_hosts
                    .get(&profile)
                    .map(|(_, host)| Arc::clone(host));
                tokio::spawn(async move {
                    let listed = match host {
                        Some(host) if host.connected().await => {
                            let sessions = host
                                .sessions()
                                .await
                                .into_iter()
                                .filter(|name| host_sessions::belongs(&profile, name))
                                .collect();
                            Response::SessionsOnHost {
                                connected: true,
                                sessions,
                            }
                        }
                        _ => Response::SessionsOnHost {
                            connected: false,
                            sessions: Vec::new(),
                        },
                    };
                    let _ = reply.send(listed);
                });
                return;
            }
            Request::EndHostSession { profile, session } => {
                if !host_sessions::belongs(&profile, &session) {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "this is no session of this profile",
                    ));
                    return;
                }
                let host = self
                    .ssh_hosts
                    .get(&profile)
                    .map(|(_, host)| Arc::clone(host));
                let remembered = self.host_sessions.clone();
                tokio::spawn(async move {
                    let ended = match host {
                        Some(host) if host.connected().await => {
                            match host.end_session(&session).await {
                                Ok(()) => {
                                    on_disk(move || remembered.forget(&session)).await;
                                    Response::Done
                                }
                                Err(failure) => error(ErrorCode::Unavailable, failure.to_string()),
                            }
                        }
                        _ => error(
                            ErrorCode::Unavailable,
                            "there is no connection to the host of this profile",
                        ),
                    };
                    let _ = reply.send(ended);
                });
                return;
            }
            Request::OpenSshPane {
                profile,
                session,
                columns,
                rows,
            } => {
                if let Err(response) = check_size(columns, rows) {
                    let _ = reply.send(response);
                    return;
                }
                // The profile is read from the disk away from the core, and
                // the core takes up the request again when it is there.
                let profiles = self.profiles.clone();
                let remembered = self.host_sessions.clone();
                let back = self.back.clone();
                tokio::spawn(async move {
                    let wanted = session.clone();
                    let read = tokio::task::spawn_blocking(move || {
                        let profile = profiles.get(&profile)?;
                        // A name is a way into a session only if it can be
                        // one of this profile. Whether the session is to
                        // be made anew if the host has lost it: only if
                        // the core itself remembers it.
                        match &wanted {
                            Some(name) if !host_sessions::belongs(&profile.id, name) => Err(error(
                                ErrorCode::Invalid,
                                "this is no session of this profile",
                            )),
                            Some(name) => {
                                let known = remembered.knows(&profile.id, name);
                                Ok((profile, known))
                            }
                            None => Ok((profile, false)),
                        }
                    });
                    let (profile, known) = match read.await {
                        Ok(Ok((profile, known))) => (Box::new(profile), known),
                        Ok(Err(response)) => {
                            let _ = reply.send(response);
                            return;
                        }
                        Err(_) => {
                            let _ = reply.send(error(
                                ErrorCode::Unavailable,
                                "the profile could not be read",
                            ));
                            return;
                        }
                    };
                    let size = PtySize { columns, rows };
                    // A core that has stopped answers nothing: the reply
                    // goes with the message, and the client hears that.
                    if let Some(back) = back.upgrade() {
                        let _ = back
                            .send(Envelope::OpenOnHost {
                                profile,
                                session: session.map(|name| (name, known)),
                                size,
                                reply,
                            })
                            .await;
                    }
                });
                return;
            }
            Request::ListProfiles {} => {
                let profiles = self.profiles.clone();
                answer_later(reply, move || profiles.list());
                return;
            }
            Request::SaveProfile { profile } => {
                let profiles = self.profiles.clone();
                answer_later(reply, move || profiles.save(&profile));
                return;
            }
            Request::DeleteProfile { id } => {
                let profiles = self.profiles.clone();
                let vault = self.vault.clone();
                answer_later(reply, move || {
                    let deleted = profiles.delete(&id);
                    // A profile that goes takes its secrets along: nothing
                    // of it is left to be found later.
                    if let (Response::Done, Some(vault)) = (&deleted, vault) {
                        for slot in [SecretSlot::Login, SecretSlot::Jump] {
                            if let Some(name) = secret_of(&id, slot) {
                                let _ = vault.delete(&name);
                            }
                        }
                    }
                    deleted
                });
                return;
            }
            Request::Vault {} => {
                let vault = self.vault.clone();
                answer_later(reply, move || vault_state(vault.as_deref()));
                return;
            }
            Request::SetUpVault { master } => {
                let vault = self.vault.clone();
                answer_later(reply, move || {
                    with_vault(
                        vault.as_deref(),
                        |vault| Ok(vault.set_up(&secret(&master))?),
                    )
                });
                return;
            }
            Request::UnlockVault { master } => {
                let vault = self.vault.clone();
                answer_later(reply, move || {
                    with_vault(
                        vault.as_deref(),
                        |vault| Ok(vault.unlock(&secret(&master))?),
                    )
                });
                return;
            }
            Request::LockVault {} => {
                let vault = self.vault.clone();
                answer_later(reply, move || {
                    with_vault(vault.as_deref(), |vault| {
                        vault.lock();
                        Ok(())
                    })
                });
                return;
            }
            Request::StoreSecret {
                profile,
                slot,
                secret: typed,
            } => {
                let profiles = self.profiles.clone();
                let vault = self.vault.clone();
                answer_later(reply, move || {
                    with_vault(vault.as_deref(), |vault| {
                        // A secret belongs to a profile that is there.
                        let name = secret_of(&profile, slot)
                            .filter(|_| profiles.get(&profile).is_ok())
                            .ok_or(NoSuchProfile)?;
                        Ok(vault.put(&name, &secret(&typed))?)
                    })
                });
                return;
            }
            Request::ForgetSecret { profile, slot } => {
                let vault = self.vault.clone();
                answer_later(reply, move || {
                    with_vault(vault.as_deref(), |vault| {
                        let name = secret_of(&profile, slot).ok_or(NoSuchProfile)?;
                        vault.delete(&name)?;
                        Ok(())
                    })
                });
                return;
            }
            Request::ImportGoProfiles {} => {
                let profiles = self.profiles.clone();
                let file = self.go_profiles.clone();
                answer_later(reply, move || {
                    import_go_profiles(&profiles, file.as_deref())
                });
                return;
            }
            Request::ListKeys {} => {
                let directory = self.ssh_directory.clone();
                answer_later(reply, move || Response::Keys {
                    keys: directory
                        .map(|directory| crate::ssh_profile::list_keys(&directory))
                        .unwrap_or_default(),
                });
                return;
            }
            Request::Agent { pane, known } => {
                if !self.panes.contains_key(&pane) {
                    let _ = reply.send(unknown(pane));
                    return;
                }
                // The host of the pane, and where on it the first process
                // of the pane is found. The host is asked beside the
                // sessions; nothing here makes a connection.
                let session = |sessions: &HashMap<PaneId, String>| {
                    sessions.get(&pane).cloned().map(agent::Root::Session)
                };
                let (host, root): (Arc<dyn Host>, _) = match self.pane_hosts.get(&pane) {
                    Some(host) => (
                        Arc::clone(host) as Arc<dyn Host>,
                        session(&self.remote_sessions),
                    ),
                    // On this machine: the session of the pane, or the
                    // program the core started for it, while it runs.
                    None => (
                        Arc::clone(&self.host),
                        session(&self.sessions).or_else(|| {
                            let process = self.processes.get(&pane)?.now()?;
                            Some(agent::Root::Process(process))
                        }),
                    ),
                };
                tokio::spawn(async move {
                    let response = match root {
                        Some(root) => agent::report(host.as_ref(), root, known).await,
                        // A pane on a host without a session, or one whose
                        // program has ended: Mimir cannot say what runs
                        // below it.
                        None => error(
                            ErrorCode::Unavailable,
                            "what runs in this pane cannot be told",
                        ),
                    };
                    let _ = reply.send(response);
                });
                return;
            }
            Request::ListPanes {} => {
                let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
                // Ids are given in the order of opening.
                panes.sort_unstable();
                let _ = reply.send(Response::Panes { panes });
                return;
            }
        };
        match self.panes.get(&pane) {
            Some(handle) => handle.send(command),
            None => command.reply(unknown(pane)),
        }
    }

    fn open_pane(
        &mut self,
        command: Option<Vec<String>>,
        directory: Option<String>,
        session: Option<String>,
        columns: u16,
        rows: u16,
    ) -> Response {
        if let Err(response) = check_size(columns, rows) {
            return response;
        }
        if command.as_ref().is_some_and(Vec::is_empty) {
            return error(ErrorCode::Invalid, "the command is empty");
        }
        // Two panes on one session would fight over its size.
        if let Some(session) = &session {
            if let Some((pane, _)) = self.sessions.iter().find(|(_, name)| *name == session) {
                return error(
                    ErrorCode::Invalid,
                    format!("pane {pane} shows the session {session} already"),
                );
            }
        }
        let spec = SessionSpec {
            session: session.clone(),
            command,
            directory: directory.map(PathBuf::from),
            size: PtySize { columns, rows },
            scrollback: self.options.scrollback,
        };
        let pane = match self.host.open(spec) {
            Ok(opened) => self.adopt(opened, columns, rows),
            Err(HostError::Spawn(message)) => return error(ErrorCode::Spawn, message),
            Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
        };
        if let Some(session) = session {
            self.sessions.insert(pane, session);
        }
        Response::PaneOpened { pane }
    }

    /// Gives a program that a host started a pane of its own.
    fn adopt(&mut self, opened: Session, columns: u16, rows: u16) -> PaneId {
        let process = opened.process();
        let (backend, backend_events) = opened.into_parts();
        let options = TerminalOptions {
            scrollback: self.options.scrollback,
            ..TerminalOptions::default()
        };
        let terminal = Terminal::with_options(columns.into(), rows.into(), options);
        let pane = PaneId(self.next_pane);
        self.next_pane += 1;
        let handle = pane::start(pane, terminal, backend, backend_events, self.events.clone());
        self.panes.insert(pane, handle);
        if let Some(process) = process {
            self.processes.insert(pane, process);
        }
        pane
    }

    /// Puts a file or a picture on the host of a pane and types its path
    /// into the pane. The upload goes over the connection the pane has;
    /// the core does not wait for it.
    fn upload_to_pane(
        &mut self,
        pane: PaneId,
        source: UploadSource,
        reply: oneshot::Sender<Response>,
    ) {
        if !self.panes.contains_key(&pane) {
            let _ = reply.send(unknown(pane));
            return;
        }
        let Some(host) = self.pane_hosts.get(&pane).cloned() else {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "the pane is on this machine: there is no host to put a file on",
            ));
            return;
        };
        // The name on the host is Mimir's: when, a random part so that no
        // name is guessed or met twice, and what kind of file it is.
        let name = match upload_name(&source) {
            Ok(name) => name,
            Err(response) => {
                let _ = reply.send(response);
                return;
            }
        };
        let back = self.back.clone();
        tokio::spawn(async move {
            let content = match source {
                UploadSource::Image { bytes, .. } => bytes,
                UploadSource::File { path } => match read_upload(&path).await {
                    Ok(content) => content,
                    Err(response) => {
                        let _ = reply.send(response);
                        return;
                    }
                },
            };
            let to = format!("{UPLOAD_DIRECTORY}/{name}");
            let path = match host.put(content, &to).await {
                Ok(path) => path,
                Err(HostError::Invalid(message)) => {
                    let _ = reply.send(error(ErrorCode::Invalid, message));
                    return;
                }
                Err(failure) => {
                    let _ = reply.send(error(ErrorCode::Unavailable, failure.to_string()));
                    return;
                }
            };
            // Old uploads go while the connection is there anyway. If that
            // fails, the upload has still happened.
            let _ = host.sweep_uploads().await;
            // The path is typed into the pane as one word for a shell,
            // without Enter: the user sends it.
            let (Ok(word), Some(back)) = (quoted(&path), back.upgrade()) else {
                let _ = reply.send(Response::Uploaded { path });
                return;
            };
            let (typed, done) = oneshot::channel();
            let paste = Request::Paste {
                pane,
                text: word,
                confirmed: true,
            };
            if back.send(Envelope::Request(paste, typed)).await.is_ok() {
                let _ = done.await;
            }
            let _ = reply.send(Response::Uploaded { path });
        });
    }

    /// Opens a pane with a shell on the host of a profile. The first pane
    /// of a host logs in in its own terminal; the later ones share its
    /// connection.
    fn open_on_host(
        &mut self,
        profile: SshProfile,
        taken_up: Option<(String, bool)>,
        size: PtySize,
    ) -> Response {
        let Some(client) = self.options.ssh.clone() else {
            return error(
                ErrorCode::Unavailable,
                "the core was started without a place for SSH connections",
            );
        };
        // The sockets of the connections are for the user alone.
        let made = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&client.control_directory);
        if let Err(failure) = made {
            return error(
                ErrorCode::Unavailable,
                format!("no place for SSH connections: {failure}"),
            );
        }
        let host = match self.ssh_hosts.get(&profile.id) {
            Some((known, host)) if *known == profile => Arc::clone(host),
            _ => {
                let host = match SshHost::new(profile.clone(), client) {
                    Ok(host) => Arc::new(host),
                    Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
                };
                // A profile that has changed gets a connection of its own;
                // the old one is not used for it and ends with the core.
                let before = self
                    .ssh_hosts
                    .insert(profile.id.clone(), (profile, Arc::clone(&host)));
                self.retired.extend(before.map(|(_, host)| host));
                host
            }
        };
        let wants_session = self
            .ssh_hosts
            .get(host.profile_id())
            .is_some_and(|(profile, _)| profile.tmux);
        // The user's own shell settings, read from their file when the
        // shell starts. A path that starts with `~/` is below the home.
        let own_settings = self
            .ssh_hosts
            .get(host.profile_id())
            .filter(|(profile, _)| profile.shell == SshShell::Own)
            .map(
                |(profile, _)| match profile.shell_settings.strip_prefix("~/") {
                    Some(below) => self.options.home.clone().unwrap_or_default().join(below),
                    None => PathBuf::from(&profile.shell_settings),
                },
            );
        // A session that is taken up is entered whatever the profile asks
        // for by now: it is there.
        if wants_session || taken_up.is_some() {
            // A session that is only named, not remembered, has to be on
            // the host: naming it makes none.
            let must_be_there = matches!(taken_up, Some((_, false)));
            // A new name is the session's for good.
            let session = match taken_up {
                Some((name, _)) => name,
                None => match host_sessions::new_name(host.profile_id()) {
                    Ok(session) => session,
                    Err(failure) => return error(ErrorCode::Unavailable, failure),
                },
            };
            let (staged, stages) = Staged::new(size);
            let (to_pane, from_stages) = mpsc::channel(STAGE_QUEUE);
            let opened = Session::new(Backend::Staged(staged), from_stages);
            let pane = self.adopt(opened, size.columns, size.rows);
            self.pane_hosts.insert(pane, Arc::clone(&host));
            self.remote_sessions.insert(pane, session.clone());
            let plan = Plan {
                own_settings: own_settings.clone(),
                wants_session: true,
                session,
                must_be_there,
                scrollback: self.options.scrollback,
                remembered: self.host_sessions.clone(),
            };
            tokio::spawn(run_stages(host, stages, to_pane, plan));
            return Response::PaneOpened { pane };
        }
        // A shell on the host goes the same way in the same steps: the
        // connection first, in the pane, then the shell over it. Panes
        // that are opened at the same moment share one connection this
        // way instead of each making its own.
        let (staged, stages) = Staged::new(size);
        let (to_pane, from_stages) = mpsc::channel(STAGE_QUEUE);
        let opened = Session::new(Backend::Staged(staged), from_stages);
        let pane = self.adopt(opened, size.columns, size.rows);
        self.pane_hosts.insert(pane, Arc::clone(&host));
        let plan = Plan {
            own_settings,
            wants_session: false,
            session: String::new(),
            must_be_there: false,
            scrollback: self.options.scrollback,
            remembered: self.host_sessions.clone(),
        };
        tokio::spawn(run_stages(host, stages, to_pane, plan));
        Response::PaneOpened { pane }
    }
}

/// How many pieces of output of a step wait for the pane.
const STAGE_QUEUE: usize = 64;

/// Written into the pane before a session starts: what stood there from
/// connecting moves up into the scrollback, where it can still be read,
/// and the screen starts empty with the cursor at the top, the way tmux
/// sees the pane of a new session. Without that, the two would disagree
/// about where on the screen everything is.
const SESSION_STARTS: &[u8] = b"\x1b[0m\x1b[2J\x1b[H";

/// Hands what a step reports to the pane until the step has ended. Gives
/// back how it ended, without having told the pane; `None` if nobody
/// listens any more.
async fn relay(
    events: &mut mpsc::Receiver<PtyEvent>,
    pane: &mpsc::Sender<PtyEvent>,
) -> Option<Exit> {
    relay_after(events, pane, None).await
}

/// How long the next pane of a host waits for a session that says nothing.
const SESSION_SETTLE: std::time::Duration = std::time::Duration::from_secs(3);

/// The same for a session that was just opened. `turn` is the turn of its
/// pane on the way to the host: it ends when the session shows that it is
/// there, by its first sign or by its end, and after [`SESSION_SETTLE`] for
/// one that says nothing. Only then is the session's own way to the host
/// open for sure, and the next pane finds the room on the connection as
/// it is.
async fn relay_after(
    events: &mut mpsc::Receiver<PtyEvent>,
    pane: &mpsc::Sender<PtyEvent>,
    mut turn: Option<tokio::sync::OwnedMutexGuard<()>>,
) -> Option<Exit> {
    let settle = tokio::time::sleep(SESSION_SETTLE);
    tokio::pin!(settle);
    loop {
        let event = tokio::select! {
            event = events.recv() => event,
            () = &mut settle, if turn.is_some() => {
                turn = None;
                continue;
            }
        };
        turn = None;
        match event {
            Some(PtyEvent::Exited(exit)) => return Some(exit),
            Some(event) => pane.send(event).await.ok()?,
            None => return Some(Exit::Unknown),
        }
    }
}

/// Reads the local file with the user's own shell settings.
async fn read_settings(file: &std::path::Path) -> Result<String, HostError> {
    let unreadable = |failure: std::io::Error| {
        HostError::Invalid(format!(
            "the file with the shell settings cannot be read: {failure}"
        ))
    };
    let size = tokio::fs::metadata(file).await.map_err(unreadable)?.len();
    if size > crate::ssh::MAX_SHELL_SETTINGS as u64 {
        return Err(HostError::Invalid(format!(
            "the file with the shell settings is larger than {} bytes",
            crate::ssh::MAX_SHELL_SETTINGS
        )));
    }
    let bytes = tokio::fs::read(file).await.map_err(unreadable)?;
    String::from_utf8(bytes)
        .map_err(|_| HostError::Invalid("the file with the shell settings is not text".to_owned()))
}

/// Ends a pane whose step could not start, with the reason in it.
async fn fail(pane: &mpsc::Sender<PtyEvent>, failure: &HostError) {
    let line = format!("{failure}\r\n").into_bytes();
    let _ = pane.send(PtyEvent::Output(line)).await;
    let _ = pane.send(PtyEvent::Exited(Exit::Lost)).await;
}

/// The name under which a secret of a profile is kept. `None` if this
/// cannot be the id of a profile.
fn secret_of(profile: &str, slot: SecretSlot) -> Option<SecretId> {
    let slot = match slot {
        SecretSlot::Login => "login",
        SecretSlot::Jump => "jump",
    };
    let hexadecimal = profile.len() == 32
        && profile
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    hexadecimal
        .then(|| SecretId::new(&format!("ssh/{profile}/{slot}")))
        .flatten()
}

/// What a typed secret becomes on its way into the vault.
fn secret(typed: &SecretText) -> Secret {
    Secret::new(typed.expose().as_bytes().to_vec())
}

/// The id names no profile a secret could belong to.
struct NoSuchProfile;

/// Why work on the vault did not succeed, as the client hears it.
enum VaultFailure {
    Vault(SecretError),
    NoSuchProfile,
}

impl From<SecretError> for VaultFailure {
    fn from(failure: SecretError) -> Self {
        Self::Vault(failure)
    }
}

impl From<NoSuchProfile> for VaultFailure {
    fn from(_: NoSuchProfile) -> Self {
        Self::NoSuchProfile
    }
}

/// Does something with the vault and says what came of it. Never why in
/// more words than the kind of the failure: nothing of a secret and
/// nothing of a file gets into an answer.
fn with_vault(
    vault: Option<&Vault>,
    work: impl FnOnce(&Vault) -> Result<(), VaultFailure>,
) -> Response {
    let Some(vault) = vault else {
        return error(
            ErrorCode::Unavailable,
            "the core was started without a place for a vault",
        );
    };
    match work(vault) {
        Ok(()) => Response::Done,
        Err(VaultFailure::NoSuchProfile) => {
            error(ErrorCode::Invalid, "there is no profile with this id")
        }
        Err(VaultFailure::Vault(failure)) => {
            let code = match failure {
                SecretError::NotSetUp | SecretError::Locked => ErrorCode::Locked,
                SecretError::Wrong => ErrorCode::WrongSecret,
                SecretError::AlreadySetUp
                | SecretError::WeakMasterPassword
                | SecretError::TooLarge
                | SecretError::NoSuchWay
                | SecretError::TooFewWays
                | SecretError::TooManyWays => ErrorCode::Invalid,
                SecretError::Damaged | SecretError::Io(_) => ErrorCode::Unavailable,
            };
            error(code, failure.to_string())
        }
    }
}

/// The state of the vault and the secrets of profiles in it.
fn vault_state(vault: Option<&Vault>) -> Response {
    let Some(vault) = vault else {
        return Response::Vault {
            status: VaultStatus::Unavailable,
            kept: Vec::new(),
        };
    };
    let status = match vault.state() {
        VaultState::NotSetUp => VaultStatus::NotSetUp,
        VaultState::Locked => VaultStatus::Locked,
        VaultState::Unlocked => VaultStatus::Unlocked,
    };
    // Only what is a secret of a profile is named: the vault may hold
    // other secrets one day.
    let mut kept: Vec<KeptSecret> = vault
        .kept()
        .unwrap_or_default()
        .iter()
        .filter_map(|name| {
            let mut parts = name.as_str().split('/');
            let (Some("ssh"), Some(profile), Some(slot), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return None;
            };
            let slot = match slot {
                "login" => SecretSlot::Login,
                "jump" => SecretSlot::Jump,
                _ => return None,
            };
            // Only under a name the core itself would have given.
            (secret_of(profile, slot).as_ref() == Some(name)).then(|| KeptSecret {
                profile: profile.to_owned(),
                slot,
            })
        })
        .collect();
    kept.sort_by(|a, b| {
        (&a.profile, a.slot != SecretSlot::Login).cmp(&(&b.profile, b.slot != SecretSlot::Login))
    });
    Response::Vault { status, kept }
}

/// Takes over the SSH profiles of the Go version from its file. A profile
/// that is here already (the same name for the same user on the same host
/// and port) is left as it is. The file is read and nothing else.
fn import_go_profiles(profiles: &Profiles, file: Option<&std::path::Path>) -> Response {
    let Some(file) = file else {
        return error(
            ErrorCode::Unavailable,
            "the core was not told where the earlier Mimir kept its profiles",
        );
    };
    // Not more than the import takes, whatever the file is.
    let limit = crate::ssh_profile::MAX_IMPORT_BYTES as u64 + 1;
    let mut text = String::new();
    let read = std::fs::File::open(file).and_then(|opened| {
        std::io::Read::read_to_string(&mut std::io::Read::take(opened, limit), &mut text)
    });
    if read.is_err() {
        // Why is not passed on: the reason of the system names the path,
        // and the answer says the one thing the user can check.
        return error(
            ErrorCode::Unavailable,
            "no file with profiles of the earlier Mimir could be read",
        );
    }
    let imported = match crate::ssh_profile::import_go(&text) {
        Ok(imported) => imported,
        Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
    };
    let mut there = match profiles.list() {
        Response::Profiles { profiles, .. } => profiles,
        other => return other,
    };
    let same = |a: &SshProfile, b: &SshProfile| {
        a.name == b.name && a.host == b.host && a.port == b.port && a.user == b.user
    };
    let (mut added, mut known) = (0, 0);
    let mut skipped = imported.skipped.len();
    for candidate in imported.profiles {
        if there
            .iter()
            .any(|profile| same(profile, &candidate.profile))
        {
            known += 1;
            continue;
        }
        match profiles.save(&candidate.profile) {
            Response::ProfileSaved { profile } => {
                added += 1;
                there.push(*profile);
            }
            // A profile that passed the check of the import and not that
            // of the store is counted with the ones that cannot be used.
            Response::ProfileRefused { .. } => skipped += 1,
            other => return other,
        }
    }
    let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    Response::ProfilesImported {
        added: count(added),
        known: count(known),
        skipped: count(skipped),
    }
}

/// What the steps of a pane on a host need to know.
struct Plan {
    /// The local file with the user's own shell settings, if the profile
    /// asks for them: the shell of a new session starts with them.
    own_settings: Option<PathBuf>,
    /// Whether the pane is to get a session in tmux on the host. Without
    /// one it gets a shell there, and the other fields about the session
    /// say nothing.
    wants_session: bool,
    /// The name of the pane's session: a new one, or one that is taken up.
    session: String,
    /// The session is not made if the host does not have it.
    must_be_there: bool,
    scrollback: usize,
    /// Where the session is written down for the next run.
    remembered: HostSessions,
}

/// Does something with the remembered sessions away from the runtime: it
/// reads and writes files.
async fn on_disk(work: impl FnOnce() + Send + 'static) {
    let _ = tokio::task::spawn_blocking(work).await;
}

/// The two steps of a pane on a host whose profile asks for a session:
/// `ssh` makes the connection in the pane, where the user sees and answers
/// what it asks; then the pane goes into a session of its own on the
/// host, which outlives the pane and the connection. A host that cannot
/// keep sessions gets a plain shell, and the pane says so.
///
/// The session is remembered from the moment it is made until it is over:
/// its program ended, or its pane was closed. A session that was lost, or
/// left because the core stops, stays remembered: the next run takes it
/// up.
async fn run_stages(host: Arc<SshHost>, stages: Stages, pane: mpsc::Sender<PtyEvent>, plan: Plan) {
    // One pane at a time is on its way to a host.
    let turn = host.turn().await;
    // The pane's place on one of the shared connections of the host, kept
    // until its session has ended.
    let place = match host.place().await {
        Ok(place) => place,
        Err(failure) => return fail(&pane, &failure).await,
    };
    // A connection that stands is used as it is, without a word.
    if !host.stands(&place).await {
        let connecting = match host.connect_for(&place, stages.size()).await {
            Ok(connecting) => connecting,
            Err(failure) => return fail(&pane, &failure).await,
        };
        let (backend, mut events) = connecting.into_parts();
        if !stages.go_on(backend) {
            return;
        }
        match relay(&mut events, &pane).await {
            Some(Exit::Code(0)) => stages.pause(),
            // No connection: the pane ends the way `ssh` did, with its
            // words in it.
            Some(exit) => {
                let _ = pane.send(PtyEvent::Exited(exit)).await;
                return;
            }
            None => return,
        }
    }
    let Plan {
        own_settings,
        wants_session,
        session,
        must_be_there,
        scrollback,
        remembered,
    } = plan;
    let kept = wants_session && host.capabilities().await.resume;
    // Whether the pane comes back to a program that ran on, or gets a
    // session that is new: asked before the session is touched.
    let resumed = kept && host.sessions().await.contains(&session);
    if must_be_there && !resumed {
        // Somebody named a session that is not there. Nothing is made in
        // its name.
        let gone = HostError::Invalid(format!("the session {session} is not on the host any more"));
        return fail(&pane, &gone).await;
    }
    if kept {
        // Written down before the session is made: a session nobody
        // remembers would run on a host unseen.
        let (remembered, profile, name) = (
            remembered.clone(),
            host.profile_id().to_owned(),
            session.clone(),
        );
        on_disk(move || remembered.remember(&profile, &name)).await;
    }
    let spec = SessionSpec {
        session: kept.then(|| session.clone()),
        command: None,
        directory: None,
        size: stages.size(),
        scrollback,
    };
    // A session that is there has its shell; only a new one starts with
    // the user's own settings. A file that cannot be read or carried ends
    // the pane with the reason: no shell with other settings than those
    // that were asked for.
    let opened = match own_settings.filter(|_| !resumed) {
        None => host.open_at(&place, spec),
        Some(file) => match read_settings(&file).await {
            Ok(settings) => host.open_with_settings(&place, spec, &settings).await,
            Err(failure) => Err(failure),
        },
    };
    let opened = match opened {
        Ok(opened) => opened,
        Err(failure) => return fail(&pane, &failure).await,
    };
    let (backend, mut events) = opened.into_parts();
    // A session that is taken up brings its own picture: tmux clears the
    // terminal and writes what the session shows.
    if kept
        && !resumed
        && pane
            .send(PtyEvent::Output(SESSION_STARTS.to_vec()))
            .await
            .is_err()
    {
        // The pane is gone: the session that was just made goes with it.
        backend.close(Closing::End);
        let name = session.clone();
        on_disk(move || remembered.forget(&name)).await;
        return;
    }
    let said = kept.then(|| Kept {
        session: session.clone(),
        resumed,
    });
    let heard = stages.go_on(backend) && pane.send(PtyEvent::Kept(said)).await.is_ok();
    let exit = if heard {
        relay_after(&mut events, &pane, Some(turn)).await
    } else {
        // The pane was closed in the meantime; the step was closed the
        // way the pane was.
        Some(Exit::Unknown)
    };
    // The session is over when tmux says so and the pane was not just
    // left running because the core stops. A session that was lost runs
    // on, and so does one that was left.
    if kept && exit == Some(Exit::Unknown) && !stages.was_left() {
        let name = session.clone();
        on_disk(move || remembered.forget(&name)).await;
    }
    if let (true, Some(exit)) = (heard, exit) {
        let _ = pane.send(PtyEvent::Exited(exit)).await;
    }
}

/// The kinds of picture that are put on a host.
const IMAGE_KINDS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// The name an upload gets on the host: `paste-` or `drop-`, the time, a
/// random part, and for a file its own name with everything but letters,
/// digits, dots, dashes and underscores replaced.
fn upload_name(source: &UploadSource) -> Result<String, Response> {
    let random = crate::store::Store::new_id()
        .map_err(|failure| error(ErrorCode::Unavailable, failure.to_string()))?;
    let random = &random[..8];
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    match source {
        UploadSource::Image { bytes, extension } => {
            if !IMAGE_KINDS.contains(&extension.as_str()) {
                return Err(error(ErrorCode::Invalid, "this is no kind of picture"));
            }
            if bytes.len() as u64 > MAX_UPLOAD {
                return Err(error(ErrorCode::Invalid, "the picture is too large"));
            }
            Ok(format!("paste-{time}-{random}.{extension}"))
        }
        UploadSource::File { path } => {
            let own = std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let harmless: String = own
                .chars()
                .map(|character| {
                    let plain = character.is_ascii_alphanumeric() || "._-".contains(character);
                    if plain {
                        character
                    } else {
                        '_'
                    }
                })
                .collect();
            // The end of the name says what kind of file it is: that part
            // is kept when the name is long.
            let from = harmless.len().saturating_sub(64);
            let kept = harmless[from..].trim_start_matches('.');
            let kept = if kept.is_empty() { "file" } else { kept };
            Ok(format!("drop-{time}-{random}-{kept}"))
        }
    }
}

/// Reads a file that is to be put on a host: a regular file of at most
/// `MAX_UPLOAD` bytes.
async fn read_upload(path: &str) -> Result<Vec<u8>, Response> {
    let unreadable = |_| error(ErrorCode::Invalid, "the file cannot be read");
    let found = tokio::fs::metadata(path).await.map_err(unreadable)?;
    if !found.is_file() {
        return Err(error(ErrorCode::Invalid, "this is no file"));
    }
    if found.len() > MAX_UPLOAD {
        return Err(error(ErrorCode::Invalid, "the file is too large"));
    }
    tokio::fs::read(path).await.map_err(unreadable)
}

/// Answers a request with work that reads or writes files, off the core's
/// own task: the core never waits for a disk.
fn answer_later(
    reply: oneshot::Sender<Response>,
    work: impl FnOnce() -> Response + Send + 'static,
) {
    tokio::spawn(async move {
        let response = tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
            error(
                ErrorCode::Unavailable,
                "the work on the stored data did not finish",
            )
        });
        let _ = reply.send(response);
    });
}

fn unknown(pane: PaneId) -> Response {
    error(ErrorCode::UnknownPane, format!("there is no pane {pane}"))
}

fn check_size(columns: u16, rows: u16) -> Result<(), Response> {
    let fits = (1..=MAX_COLUMNS).contains(&usize::from(columns))
        && (1..=MAX_SCREEN_LINES).contains(&usize::from(rows));
    if fits {
        Ok(())
    } else {
        Err(error(
            ErrorCode::Invalid,
            format!(
                "a pane has 1 to {MAX_COLUMNS} columns and 1 to {MAX_SCREEN_LINES} rows, \
                 not {columns} by {rows}"
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_step_that_cannot_start_says_why_and_ends_as_lost() {
        let (pane, mut heard) = mpsc::channel(4);

        fail(&pane, &HostError::Spawn("ssh was not found".to_owned())).await;

        // The reason is written into the pane, and the pane does not claim
        // that a program has ended: none was reached.
        match heard.recv().await {
            Some(PtyEvent::Output(line)) => {
                let line = String::from_utf8_lossy(&line).into_owned();
                assert!(line.contains("ssh was not found"), "{line}");
                assert!(line.ends_with("\r\n"), "{line:?}");
            }
            other => panic!("no reason: {other:?}"),
        }
        assert!(matches!(
            heard.recv().await,
            Some(PtyEvent::Exited(Exit::Lost))
        ));
    }
}
