//! The socket the hooks of agents send to: where `mimir-hook` tells the
//! core what Claude Code in a pane does.
//!
//! The program binds `$XDG_RUNTIME_DIR/mimir-rs/hook.sock` ([`socket_path`]),
//! in the same private directory as the control socket, and hands the bound
//! socket to the core ([`crate::CoreOptions::hooks`]). The core serves it
//! for as long as it runs and puts its path into the environment of every
//! pane on this machine; SSH hosts never get it.
//!
//! # A connection
//!
//! - Only the user who runs Mimir: the directory of the socket is this
//!   user's and closed to everyone else, the socket is, and every process
//!   that connects is asked who it is by its peer credentials. Another
//!   user, or a process whose number the system does not tell, is closed
//!   without a word.
//! - At most [`MAX_CONNECTIONS`] at once; a further one is answered
//!   `ask rate` at once, unread, and closed ([`turn_away`]): a checking hook
//!   must never read a full socket as "Mimir is away".
//! - One line of at most [`hooks::MAX_LINE`] bytes, within [`READ_PATIENCE`].
//!   Nothing else is read.
//! - The line is read by [`hooks::parse_line`]: the core takes nothing of
//!   the hook program at its word. The pane is the core's to find, by the
//!   processes ([`lineage::ancestry`], [`hooks::proven_among`]); the ancestry
//!   of the sender is read first, while it still waits for its answer.
//! - Every line gets one entry in the audit log, with the role `hook`: the
//!   event and the pane it was taken for, or `unknown_pane` if no pane was
//!   proven, or `hook_invalid` with `protocol` for a line that is no
//!   message. No session, no tool of the agent, nothing it said. If the
//!   entry cannot be written, the event is dropped: nothing happens that the
//!   log does not know of.
//! - Then the sender gets one byte, whatever became of its line, and the
//!   connection is closed.
//!
//! Nothing here writes to standard output or standard error. Nothing of a
//! hook goes to AI clients: what the core keeps of it shows in the window.

use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mimir_proto::control::RefusalCode;
use mimir_proto::{AgentKind, PaneId, PermissionMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::access::PatternReading;
use crate::access_server::remove_socket;
use crate::agent::Root;
use crate::arrived::Arrived;
use crate::audit::{
    AuditEntry, AuditLog, AuditOpenError, AuditOutcome, AuditSink, CheckRecord, RefusedKey, HOOK,
    HOOK_CHECK, HOOK_CLIENT,
};
use crate::core::{About, CoreLink, Speaker};
use crate::guard::{self, Call, CheckLine, CheckRate, Verdict};
use crate::hooks;
use crate::lineage::{self, seen_in_proc, ProcessId};
use crate::pane_mark::PaneMark;
use crate::record::{self, RecordLine, RecordSite};
use crate::remote_hooks::AGENT;
use crate::seal::{self, Seals};
use crate::store::Store;

mod auto;
mod found;
pub(crate) mod hold;
mod reading;
mod watch;
pub(crate) use found::{Found, Loss, Losses, Placed};
pub(crate) use reading::STORE_PATIENCE;
pub(crate) use watch::SocketWatch;

/// Hooks served at once. A further one is answered with [`turn_away`]: a
/// check is asked, the line of an event is lost.
pub const MAX_CONNECTIONS: usize = 8;
/// How long a hook may take for its line.
pub const READ_PATIENCE: Duration = Duration::from_secs(1);
/// How long the host may take to say what runs in the sessions of the
/// panes a line may be for.
const FIRST_PATIENCE: Duration = Duration::from_secs(1);
/// How long a hook may take to take its answer.
pub(crate) const WRITE_PATIENCE: Duration = Duration::from_millis(500);
/// How long accepting rests after it failed.
pub(crate) const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
/// What a hook is answered: one byte.
pub(crate) const ACK: &[u8] = b"\n";

/// The name of that socket in the runtime directory of its instance.
pub const SOCKET_NAME: &str = "hook.sock";

/// Where the socket of the hooks of the running Mimir is:
/// `$XDG_RUNTIME_DIR/mimir-rs/hook.sock`, beside the control socket.
/// `None` without an absolute `XDG_RUNTIME_DIR`. `variable` looks up an
/// environment variable.
pub fn socket_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(
        crate::instance::current()
            .runtime(variable)?
            .join(SOCKET_NAME),
    )
}

#[derive(Debug, thiserror::Error)]
pub enum HookError {
    #[error("the path of the socket is not absolute: {0}")]
    PathNotAbsolute(PathBuf),
    #[error("the directory of the socket is open to other users: {0}")]
    DirectoryNotPrivate(PathBuf),
    #[error("there is something at the path of the socket already: {0}")]
    PathExists(PathBuf),
    #[error("cannot listen on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Audit(#[from] AuditOpenError),
}

/// The socket of the hooks, bound and not yet served, with the audit log
/// its lines are written into. Dropping it removes the socket.
pub struct HookListener {
    path: PathBuf,
    /// Device and inode of the socket made here. Only that one is removed.
    socket: (u64, u64),
    listener: Option<std::os::unix::net::UnixListener>,
    log: Arc<AuditLog>,
}

impl std::fmt::Debug for HookListener {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HookListener")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The directory below the audit directory that holds the log of the
/// events of hooks, with the same form, rotation and limits as the log of
/// the control interface.
pub const LOG_DIRECTORY: &str = "hooks";

impl HookListener {
    /// Binds `path` and opens the audit log of hook events in
    /// [`LOG_DIRECTORY`] below `audit_directory` (the directory of the log
    /// of the control interface). Needs no runtime: the core serves it on its own.
    ///
    /// Only the user who runs the program can connect: the directory of
    /// the socket must be this user's and closed to everyone else, and the
    /// socket is made for its owner alone. What is at `path` already is
    /// never removed or replaced; a socket an earlier run left behind is
    /// the caller's to clear first.
    pub fn bind(path: &Path, audit_directory: &Path) -> Result<Self, HookError> {
        if !path.is_absolute() {
            return Err(HookError::PathNotAbsolute(path.to_owned()));
        }
        let io = |source| HookError::Io {
            path: path.to_owned(),
            source,
        };
        let me = rustix::process::getuid().as_raw();
        let directory = path
            .parent()
            .ok_or_else(|| HookError::PathNotAbsolute(path.to_owned()))?;
        let around = std::fs::metadata(directory).map_err(io)?;
        if !around.is_dir() || around.uid() != me || around.mode() & 0o077 != 0 {
            return Err(HookError::DirectoryNotPrivate(directory.to_owned()));
        }
        if path.symlink_metadata().is_ok() {
            return Err(HookError::PathExists(path.to_owned()));
        }
        // The log first: without it no line would be taken. The events of
        // hooks have a log of their own beside the one of the control
        // interface: an agent at work sends one or two for every tool call,
        // and they must not push the calls of AI clients out of theirs.
        let log = Arc::new(AuditLog::open(&audit_directory.join(LOG_DIRECTORY))?);
        let listener = std::os::unix::net::UnixListener::bind(path).map_err(io)?;
        let made = match std::fs::symlink_metadata(path) {
            Ok(made) if made.file_type().is_socket() && made.uid() == me => made,
            Ok(_) => return Err(HookError::PathExists(path.to_owned())),
            Err(source) => return Err(io(source)),
        };
        let socket = (made.dev(), made.ino());
        let closed = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .and_then(|()| listener.set_nonblocking(true));
        if let Err(source) = closed {
            remove_socket(path, socket);
            return Err(io(source));
        }
        Ok(Self {
            path: path.to_owned(),
            socket,
            listener: Some(listener),
            log,
        })
    }

    /// Where the socket is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The audit log of the events of hooks: the hooks of SSH hosts are
    /// written into it as well, and what the user had Mimir write into
    /// their settings files.
    pub(crate) fn log(&self) -> Arc<AuditLog> {
        Arc::clone(&self.log)
    }
}

impl Drop for HookListener {
    fn drop(&mut self) {
        remove_socket(&self.path, self.socket);
    }
}

/// What the connections share.
struct Shared {
    link: CoreLink,
    log: Arc<AuditLog>,
    checker: Checker,
    losses: Losses,
}

/// What judges the checks of the checking hook on one socket
/// (`crate::guard`): the store with the user's own dangerous patterns and
/// the count of checks of each pane in the current second.
pub(crate) struct Checker {
    store: Option<Arc<Store>>,
    /// There is a data directory and it does not open
    /// (`crate::data_place`): which patterns hold cannot be said, so every
    /// command is asked about. Never set for a core without a place.
    blind: bool,
    /// The seals the patterns are read with; `None`: those of the process
    /// ([`seal::for_process`]), set by the core that has the vault.
    seals: Option<Seals>,
    rate: std::sync::Mutex<CheckRate>,
    /// Which hosts decide nothing but their bar list.
    modes: Arc<crate::bar_sets::Modes>,
    /// The deadline of what is read from the store for a check
    /// ([`reading`]).
    readings: reading::Readings,
    /// Whether a pane is in auto mode ([`auto`]).
    auto: auto::AutoOf,
}

impl Checker {
    /// With this store, or without one. Not for anybody outside this
    /// module: "no store" has two meanings, and only [`Checker::of`] tells
    /// them apart (finding SO-7 of the review of 25 December 2026: the
    /// sockets of SSH hosts still built their checker from an `Option`).
    fn new(store: Option<Arc<Store>>) -> Self {
        Self {
            store,
            blind: false,
            seals: None,
            rate: std::sync::Mutex::new(CheckRate::default()),
            modes: Arc::default(),
            readings: reading::Readings::default(),
            auto: auto::AutoOf::default(),
        }
    }

    /// The same checker with the modes of the hosts every connection of
    /// this run shares (`HookServing::modes` in `crate::remote_hooks`).
    pub(crate) fn sharing(self, modes: Arc<crate::bar_sets::Modes>) -> Self {
        Self { modes, ..self }
    }

    /// The checker of a run, by the place of its entries: without a place
    /// there are no patterns and nothing is in doubt; with one that cannot
    /// be used there may be patterns nobody can read, and everything is in
    /// doubt (finding SF-1 of the audit of 25 December 2026).
    pub(crate) fn of(place: &crate::data_place::DataPlace) -> Self {
        match place {
            crate::data_place::DataPlace::NoPlace(_) => Self::new(None),
            crate::data_place::DataPlace::Unusable(_) => Self {
                blind: true,
                ..Self::new(None)
            },
            crate::data_place::DataPlace::Open(store) => Self::new(Some(Arc::clone(store))),
        }
    }

    /// Reads the mode of a host whose connection begins, so that a vault that
    /// locks before its first check does not change it
    /// ([`crate::bar_sets::Modes`]).
    pub(crate) fn begins_for(&self, profile: &str) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let modes = Arc::clone(&self.modes);
        let seals = self.seals.clone().unwrap_or_else(seal::for_process);
        let profile = profile.to_owned();
        tokio::task::spawn_blocking(move || drop(modes.of(&store, &seals, &profile)));
    }

    /// A checker that reads the patterns with these seals, for tests.
    #[cfg(test)]
    pub(crate) fn with_seals(store: Option<Arc<Store>>, seals: Seals) -> Self {
        Self {
            seals: Some(seals),
            ..Self::new(store)
        }
    }

    /// The same checker with these readings, for the tests of their
    /// deadline.
    #[cfg(test)]
    pub(crate) fn reading(self, readings: reading::Readings) -> Self {
        Self { readings, ..self }
    }

    #[cfg(test)]
    pub(crate) fn readings(&self) -> &reading::Readings {
        &self.readings
    }

    /// Whether a vault is there and does not let anything be given right
    /// now, by the seals this checker reads with: no call is held then, and
    /// what is held ends ([`hold`]).
    pub(crate) fn vault_waits(&self) -> bool {
        let seals = self.seals.clone().unwrap_or_else(seal::for_process);
        crate::core::held_calls::vault_waits(seals.state())
    }

    /// The verdict on a call by the rules of the core and the user's own
    /// patterns as they hold now: where it cannot be said which hold, a
    /// command is asked about (`patterns_unknown`, finding M4 of the third
    /// review). Nothing is written or told here.
    ///
    /// On a host whose profile says "only bar" the user's patterns are no part
    /// of it: what is on the bar list is denied, and nothing else is decided
    /// ([`guard::verdict_only_bar`]). `profile` is the host the check came
    /// from; for this machine an entry of its own says the same
    /// ([`crate::bar_sets::LocalMode`]).
    pub(crate) async fn judge(&self, call: Call, profile: Option<&str>) -> Verdict {
        self.judge_as(call, profile, false).await
    }

    /// Whether this pane has room for one more judgement right now: a held
    /// call is judged like a check and counts like one (finding L3 of the
    /// review of `w-ask`: holding went past the rate of the checks).
    pub(crate) fn takes_one(&self, pane: Option<PaneId>) -> bool {
        self.rate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(pane, std::time::Instant::now())
    }

    /// The verdict on a call that is held, and whether its question is kept
    /// for the user, so that no AI client may say yes to it
    /// ([`guard::held_on`]). On a host that decides only its bar list the
    /// user's patterns are no part of either.
    pub(crate) async fn judge_held(&self, call: Call, profile: Option<&str>) -> (Verdict, bool) {
        let by = match &self.store {
            None => reading::JudgedBy::Patterns(PatternReading {
                patterns: Vec::new(),
                doubtful: self.blind,
            }),
            Some(store) => {
                let seals = self.seals.clone().unwrap_or_else(seal::for_process);
                self.readings
                    .read(
                        Arc::clone(store),
                        seals,
                        Arc::clone(&self.modes),
                        profile.map(str::to_owned),
                    )
                    .await
            }
        };
        match by {
            reading::JudgedBy::OnlyBar(mode) => {
                let judged = call.clone();
                let verdict =
                    guard::only_bar_within(call, mode.bar, mode.autonomous, guard::JUDGE_PATIENCE)
                        .await;
                let kept = mimir_judge::call::kept_for_the_user(&judged, &[], &verdict);
                (verdict, kept)
            }
            reading::JudgedBy::Patterns(read) => {
                guard::held_within(call, read, guard::JUDGE_PATIENCE).await
            }
        }
    }

    /// [`Checker::judge`]; `in_auto`: for an agent in a pane that is in auto
    /// mode. A host that decides only its bar list asks no such question.
    async fn judge_as(&self, call: Call, profile: Option<&str>, in_auto: bool) -> Verdict {
        // Without a place there are no patterns and no modes, and nothing is
        // in doubt; with a place that does not open everything is (`blind`,
        // finding SF-1). With a store, both are read within one deadline; a store
        // that does not answer in time is patterns in doubt
        // ([`reading::Readings::read`], finding S11).
        let by = match &self.store {
            None => reading::JudgedBy::Patterns(PatternReading {
                patterns: Vec::new(),
                doubtful: self.blind,
            }),
            Some(store) => {
                let seals = self.seals.clone().unwrap_or_else(seal::for_process);
                self.readings
                    .read(
                        Arc::clone(store),
                        seals,
                        Arc::clone(&self.modes),
                        profile.map(str::to_owned),
                    )
                    .await
            }
        };
        match by {
            reading::JudgedBy::OnlyBar(mode) => {
                guard::only_bar_within(call, mode.bar, mode.autonomous, guard::JUDGE_PATIENCE).await
            }
            reading::JudgedBy::Patterns(read) if in_auto => {
                guard::auto_verdict_within(call, read, guard::JUDGE_PATIENCE).await
            }
            reading::JudgedBy::Patterns(read) => {
                guard::verdict_within(call, read, guard::JUDGE_PATIENCE).await
            }
        }
    }

    /// The verdict on a call for a pane (`None`: no pane proven), written
    /// into the log of hooks with the profile of the SSH host it came from,
    /// and told to the core for the window. The text of the call is
    /// dropped here; the log and the core get fixed words only. `mode` is
    /// what the hook said of the agent, for the window and the record; the
    /// verdict is found without it.
    pub(crate) async fn check(
        &self,
        call: Call,
        said: (Option<PermissionMode>, About),
        pane: Option<PaneId>,
        profile: Option<&str>,
        log: &Arc<AuditLog>,
        link: &CoreLink,
    ) -> Verdict {
        let tool = call.tool;
        // What was judged, for the record of the agents of the pane: the
        // core keeps a denial or a question there if the record is on.
        let judged = call.clone();
        let room = self
            .rate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(pane, std::time::Instant::now());
        let verdict = if room {
            let usual = self.judge(call, profile).await;
            // Only a question auto mode can leave out has the gate asked.
            let in_auto = match pane {
                Some(pane) if auto::is_liftable(&usual) => {
                    self.auto.has(pane, judged.directory()).await
                }
                _ => false,
            };
            if in_auto {
                self.judge_as(judged.clone(), profile, true).await
            } else {
                usual
            }
        } else {
            Verdict::ask("rate")
        };
        // The core hears of the verdict before the log is written: the log
        // waits for the disk, and a question of the hook has to stand in the
        // core before the dialog can (finding M1 of the review of
        // `d5067bfd..52146341`). It only ever makes the core stricter.
        let site = match profile {
            Some(profile) => RecordSite::Host(profile.to_owned()),
            None => RecordSite::Local,
        };
        let at_ms = now_ms();
        if let Some(pane) = pane {
            link.checked(site.clone(), pane, verdict, said, at_ms).await;
        }
        record_check(log, tool, &verdict, pane, profile).await;
        if let Some(pane) = pane {
            link.record_check(site, pane, judged, verdict, at_ms).await;
        }
        verdict
    }
}

/// For how long the refused lines of one kind of a host are one entry.
const REFUSED_SPAN: Duration = Duration::from_secs(60);

/// Whether a refused line of a host gets an entry of its own: the first of
/// its kind in a minute does ([`AuditLog::first_refused`]), the others are
/// one entry with their number when the minute is over. Every refused line
/// of a host asks here, so that no host can fill the log with them.
fn has_entry(
    log: &Arc<AuditLog>,
    tool: &'static str,
    code: RefusalCode,
    profile: &str,
    span: Duration,
) -> bool {
    let key = RefusedKey {
        profile: profile.to_owned(),
        tool,
        code,
    };
    if !log.first_refused(&key) {
        return false;
    }
    let log = Arc::clone(log);
    tokio::spawn(async move {
        tokio::time::sleep(span).await;
        let more = log.take_refused(&key);
        if more > 0 {
            let write = move || log.record_refused_more(now_ms(), &key, more);
            let _ = tokio::task::spawn_blocking(write).await;
        }
    });
    true
}

/// Writes the entry of one check into the log, away from the runtime.
/// False if it could not be written; the verdict stands all the same: it
/// only ever makes Claude Code stricter, or leaves it to its own rules.
/// A check of a host for no pane, or beyond the bound of its pane, may be
/// counted instead ([`has_entry`]).
pub(crate) async fn record_check(
    log: &Arc<AuditLog>,
    tool: &'static str,
    verdict: &Verdict,
    pane: Option<PaneId>,
    profile: Option<&str>,
) -> bool {
    let refused = match pane {
        None => Some(RefusalCode::UnknownPane),
        Some(_) if verdict.rule == "rate" => Some(RefusalCode::Busy),
        Some(_) => None,
    };
    if let (Some(code), Some(profile)) = (refused, profile) {
        if !has_entry(log, HOOK_CHECK, code, profile, REFUSED_SPAN) {
            return true;
        }
    }
    let record = CheckRecord {
        time: now_ms(),
        pane: pane.map(|pane| pane.0),
        profile: profile.map(str::to_owned),
        checked: if tool.is_empty() { "unknown" } else { tool },
        verdict: verdict.decision.word(),
        rule: verdict.rule,
    };
    let log = Arc::clone(log);
    matches!(
        tokio::task::spawn_blocking(move || log.record_check(&record)).await,
        Ok(Ok(()))
    )
}

/// The answer to a line of the checking hook, and what of it did not reach
/// the core.
pub(crate) struct Answered {
    /// `None`: the line wants no verdict, and gets the one byte of an event.
    pub(crate) verdict: Option<Verdict>,
    pub(crate) lost: Option<Loss>,
}

/// The answer to a line that is a check, as it was read
/// ([`guard::read_check_line`]): the verdict, after the pane was found by
/// `find_pane` for the mark the line names. `None` for a line that is no
/// check. The caller tells the core of what was lost before it answers: the
/// hook asks Claude Code right after that.
pub(crate) async fn answer_check<F, P>(
    line: &[u8],
    find_pane: F,
    checker: &Checker,
    profile: Option<&str>,
    log: &Arc<AuditLog>,
    link: &CoreLink,
) -> Option<Answered>
where
    F: FnOnce(PaneMark) -> P,
    P: std::future::Future<Output = Placed>,
{
    let answered = |verdict, lost| {
        Some(Answered {
            verdict: Some(verdict),
            lost,
        })
    };
    // The other last word: the hook asks nothing about this call. Only the
    // one of this machine says it; its check has an entry in the log already.
    if let Some(settled) = guard::read_settled_line(line).filter(|_| profile.is_none()) {
        let placed = match settled.mark {
            Some(mark) => find_pane(mark).await,
            None => Found::Unknown.into(),
        };
        if let Found::Pane(pane) = placed.found {
            let by = placed.speaker().await;
            link.hook_settled(pane, settled.call, by).await;
        }
        return Some(Answered {
            verdict: None,
            lost: placed.found.loss(),
        });
    }
    // The last word of the hook on a call, where that is a question: the
    // core hears that Claude Code asks because of Mimir, by whichever way
    // the hook came to it, before the hook answers Claude Code (finding M1
    // of the review of `d5067bfd..52146341`). The core first, then the log.
    if let Some(asked) = guard::read_asked_line(line) {
        let verdict = Verdict::ask(asked.rule);
        let placed = match asked.mark {
            Some(mark) => find_pane(mark).await,
            None => Found::Unknown.into(),
        };
        let found = placed.found;
        let pane = found.pane();
        let is_news = match pane {
            Some(pane) => {
                // Nothing settles this call any more: how many entries there
                // are does not matter, and the question is waited for.
                let about = About {
                    call: asked.call,
                    by: Speaker {
                        agent: placed.agent,
                        entries: None,
                    },
                };
                link.hook_asked(pane, verdict.rule, about).await
            }
            None => true,
        };
        // Mimir's hook asked somewhere here: as long as nobody can say where,
        // any pane may be the one (finding M3 a).
        let lost = match found {
            Found::Pane(_) => None,
            Found::Nobody | Found::Unknown => Some(Loss::OfAny),
            Found::NotProven(pane) => Some(Loss::Of(pane)),
        };
        // A question the core knew of has its entry: that of the check.
        if is_news {
            record_check(log, "", &verdict, pane, profile).await;
        }
        return answered(verdict, lost);
    }
    match guard::read_check_line(line) {
        CheckLine::NotACheck => None,
        CheckLine::Unreadable(verdict) => {
            record_check(log, "", &verdict, None, profile).await;
            answered(verdict, Some(Loss::OfAny))
        }
        CheckLine::Check {
            mark,
            call,
            mode,
            id,
        } => {
            // Without a mark it is no pane's of this Mimir: the hook asks
            // every Mimir of the user, and tells its mark to one.
            let placed = match mark {
                Some(mark) => find_pane(mark).await,
                None => Found::Nobody.into(),
            };
            let pane = placed.found.pane();
            let by = match (pane, profile) {
                (Some(_), None) => placed.speaker().await,
                _ => Speaker::default(),
            };
            let said = (mode, About { call: id, by });
            let verdict = checker.check(call, said, pane, profile, log, link).await;
            answered(verdict, placed.found.loss())
        }
    }
}

/// Serves the socket until the core stops (and drops this). The socket is
/// removed when this ends. `checker` reads the user's own dangerous patterns
/// for the checking hook ([`Checker::of`]).
pub(crate) async fn serve(mut hooks: HookListener, link: CoreLink, checker: Checker) {
    let Some(listener) = hooks
        .listener
        .take()
        .and_then(|listener| UnixListener::from_std(listener).ok())
    else {
        return;
    };
    let me = rustix::process::getuid().as_raw();
    let shared = Arc::new(Shared {
        link,
        log: Arc::clone(&hooks.log),
        checker,
        losses: Losses::default(),
    });
    let free = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    // Out of file descriptors, for example; do not spin.
                    tokio::time::sleep(ACCEPT_PAUSE).await;
                    continue;
                };
                // Who cannot be told is not this user, and a process
                // without a number cannot be found among the panes. One of
                // this user's may have been a hook all the same.
                let Some(peer) = stream.peer_cred().ok().filter(|peer| peer.uid() == me) else {
                    continue;
                };
                if !peer.pid().is_some_and(|pid| pid > 0) {
                    shared.lost_beside();
                    continue;
                }
                // Which process has that number now, before it can end and
                // the number be given to another one. One that is gone
                // already proves nothing.
                let Some(sender) = Arrived::of(&stream, &peer) else {
                    turn_away(&stream);
                    shared.lost_beside();
                    continue;
                };
                match Arc::clone(&free).try_acquire_owned() {
                    Ok(slot) => {
                        connections.spawn(connection(stream, sender, Arc::clone(&shared), slot));
                    }
                    Err(_) => {
                        turn_away(&stream);
                        shared.lost_beside();
                    }
                }
            }
        }
    }
}

impl Shared {
    /// Tells the core of a line that did not reach it, and is back once the
    /// core has that in its queue: before the hook hears anything.
    async fn lost(&self, lost: Option<Loss>) {
        match lost {
            None => {}
            Some(Loss::Of(pane)) => self.link.lost_local(Some(pane)).await,
            Some(Loss::OfAny) => self.losses.tell(self.link.lost_local(None)).await,
        }
    }

    /// The same from the loop that takes the connections, which waits for
    /// nobody.
    fn lost_beside(self: &Arc<Self>) {
        let shared = Arc::clone(self);
        tokio::spawn(async move { shared.lost(Some(Loss::OfAny)).await });
    }
}

/// Answers a connection beyond a limit, unread: `ask rate`, the answer of
/// a check over the bound of its pane, and closes it when it is dropped.
///
/// Never just closed (finding H1 of the review of 22 December 2026): an
/// agent can fill the socket with connections of its own, and a checking
/// hook on an autonomous host would read a closed connection as "Mimir is
/// away" and give no decision. Never waits: a new connection has room for
/// these few bytes, and what does not fit is dropped.
pub(crate) fn turn_away(stream: &UnixStream) {
    let _ = stream.try_write(Verdict::ask("rate").answer_line().as_bytes());
}

/// How reading the line of a hook ended.
pub(crate) enum Line {
    /// The line, without its line break.
    Complete(Vec<u8>),
    /// More than a line may have, or no line break before the end: no
    /// message.
    Invalid,
    /// Nothing came, or nothing in time.
    Nothing,
}

/// One hook, from its line to its answer. `_slot` is its place among the
/// connections and becomes free with it.
async fn connection(
    mut stream: UnixStream,
    sender: Arrived,
    shared: Arc<Shared>,
    slot: OwnedSemaphorePermit,
) {
    let line = timeout(READ_PATIENCE, read_line(&mut stream))
        .await
        .unwrap_or(Line::Nothing);
    if matches!(line, Line::Nothing) {
        // It was accepted and said nothing: whatever it was to say is lost.
        shared.lost(Some(Loss::OfAny)).await;
        return;
    }
    // Whose word it is. Nobody's where the outer process of a box connected
    // and is not believed: then no pane is proven for the line, and the log
    // says so (`unknown_pane`).
    let sender = sender.who(|process| shared.link.is_box(process)).await;
    match line {
        Line::Nothing => return,
        Line::Invalid => {
            record(
                &shared.log,
                hooks::INVALID_WORD,
                None,
                Some(RefusalCode::Protocol),
                None,
            )
            .await;
            shared.lost(Some(Loss::OfAny)).await;
        }
        Line::Complete(line) => {
            // A call that is held: answered once somebody who may has said
            // yes or no, and until then its place at the socket is free
            // ([`hold`]).
            let link = shared.link.clone();
            let find_pane = |mark: PaneMark| async move { proven_pane(sender, mark, &link).await };
            let serving = hold::Serving {
                checker: &shared.checker,
                profile: None,
                log: &shared.log,
                core: &shared.link,
                patience: hold::PATIENCE,
            };
            let mut place = Some(slot);
            if hold::serve(&line, &mut stream, find_pane, &serving, &mut place).await {
                return;
            }
            // A check is answered with its verdict instead of the one byte.
            let link = shared.link.clone();
            let find_pane = |mark: PaneMark| async move { placed(sender, mark, &link).await };
            let checked = answer_check(
                &line,
                find_pane,
                &shared.checker,
                None,
                &shared.log,
                &shared.link,
            )
            .await;
            if let Some(Answered { verdict, lost }) = checked {
                shared.lost(lost).await;
                let answer = verdict.map(|verdict| verdict.answer_line());
                let answer = answer.as_deref().map_or(ACK, str::as_bytes);
                let _ = timeout(WRITE_PATIENCE, stream.write_all(answer)).await;
                return;
            }
            // A line of the record: its pane is proven like that of an
            // event; the core decides by its level what is kept.
            let link = shared.link.clone();
            let find_pane = |mark: PaneMark| async move { proven_pane(sender, mark, &link).await };
            let recorded = take_record(
                &line,
                find_pane,
                RecordSite::Local,
                &shared.log,
                &shared.link,
            )
            .await;
            let lost = match recorded {
                Recorded::No => take(&line, sender, &shared).await,
                Recorded::Yes { lost } => lost,
            };
            shared.lost(lost).await;
        }
    }
    let _ = timeout(WRITE_PATIENCE, stream.write_all(ACK)).await;
}

/// What became of a line that may be one of the record.
pub(crate) enum Recorded {
    /// It is none.
    No,
    Yes {
        lost: Option<Loss>,
    },
}

/// Takes a line of the record of the agents (`crate::record`):
/// [`Recorded::No`] if the line is none, so that it is read as an event. A line that has the
/// member `record` but not its form is dropped with an entry `hook_record`
/// refused for `protocol`. Otherwise its pane is found by `find_pane` for
/// the mark it names, the log gets an entry with the pane (or
/// `unknown_pane`), and the core gets the record for that pane. Nothing of
/// what it says goes into the log.
pub(crate) async fn take_record<F, P>(
    line: &[u8],
    find_pane: F,
    site: RecordSite,
    log: &Arc<AuditLog>,
    link: &CoreLink,
) -> Recorded
where
    F: FnOnce(PaneMark) -> P,
    P: std::future::Future<Output = Found>,
{
    let profile = match &site {
        RecordSite::Local => None,
        RecordSite::Host(profile) => Some(profile.clone()),
    };
    match record::read_record_line(line) {
        RecordLine::NotARecord => Recorded::No,
        RecordLine::Unreadable => {
            record(
                log,
                record::AUDIT_WORD,
                None,
                Some(RefusalCode::Protocol),
                profile.as_deref(),
            )
            .await;
            let lost = Some(Loss::OfAny);
            Recorded::Yes { lost }
        }
        RecordLine::Record {
            mark,
            record: taken,
        } => {
            let at_ms = now_ms();
            let found = find_pane(mark).await;
            let pane = found.pane();
            let refusal = pane.is_none().then_some(RefusalCode::UnknownPane);
            let word = crate::record::AUDIT_WORD;
            let logged = record(log, word, pane, refusal, profile.as_deref()).await;
            if let (true, Some(pane)) = (logged, pane) {
                link.record(site, pane, *taken, at_ms).await;
            }
            let lost = found.loss_if_dropped(!logged);
            Recorded::Yes { lost }
        }
    }
}

/// The pane of this machine a line with this mark from this sender is
/// for, proven by the processes, as for an event.
async fn proven_pane(sender: Option<ProcessId>, mark: PaneMark, link: &CoreLink) -> Found {
    placed(sender, mark, link).await.found
}

/// The same, with the Claude Code whose hook it is: the nearest one above the
/// sender, within the pane.
async fn placed(sender: Option<ProcessId>, mark: PaneMark, link: &CoreLink) -> Placed {
    let Some(sender) = sender else {
        return Found::Unknown.into();
    };
    let chain = tokio::task::spawn_blocking(move || lineage::ancestry(sender, seen_in_proc))
        .await
        .ok()
        .flatten();
    // Gone by now, or nobody can read where it comes from.
    let Some(chain) = chain else {
        return Found::Unknown.into();
    };
    let (found, first) = pane_and_first(&chain, mark, link).await;
    let agent = match first {
        Some(first) => nearest_agent(chain, first, AGENT).await.1,
        None => None,
    };
    Placed { found, agent }
}

/// How a line of a hook of this agent stands to the agents above it within the
/// pane whose first process is `first`, and the nearest of them.
async fn nearest_agent(
    chain: Vec<ProcessId>,
    first: u32,
    agent: AgentKind,
) -> (hooks::bound::Above, Option<ProcessId>) {
    let looked = move || {
        let numbers: Vec<u32> = chain.iter().map(|process| process.number).collect();
        let command_of = hooks::bound::command_in_proc;
        let nearest = hooks::bound::nearest(&numbers, first, agent, command_of);
        (
            hooks::bound::above(&numbers, first, agent, command_of),
            chain
                .iter()
                .find(|process| Some(process.number) == nearest)
                .copied(),
        )
    };
    tokio::task::spawn_blocking(looked)
        .await
        .unwrap_or((hooks::bound::Above::One, None))
}

/// Reads up to the first line break, and never more than a line may have:
/// a line of a check ([`guard::MAX_CHECK_LINE`]) at most; a line of an
/// event is held to [`hooks::MAX_LINE`] when it is read
/// ([`hooks::parse_line`]).
pub(crate) async fn read_line(stream: &mut UnixStream) -> Line {
    let mut line = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let read = match stream.read(&mut buffer).await {
            Ok(0) if line.is_empty() => return Line::Nothing,
            Ok(0) => return Line::Invalid,
            Ok(read) => read,
            Err(_) => return Line::Nothing,
        };
        let part = &buffer[..read];
        let end = part.iter().position(|byte| *byte == b'\n');
        let part = &part[..end.unwrap_or(part.len())];
        // The line break is one of the bytes a line may have.
        if line.len() + part.len() > guard::MAX_CHECK_LINE {
            return Line::Invalid;
        }
        line.extend_from_slice(part);
        if end.is_some() {
            return Line::Complete(line);
        }
    }
}

/// What the core makes of a line: the pane it is for, the entry in the log,
/// and the event for the core. Gives back what of it did not reach the core.
async fn take(line: &[u8], sender: Option<ProcessId>, shared: &Shared) -> Option<Loss> {
    let Some((mark, event)) = hooks::parse_line(line) else {
        record(
            &shared.log,
            hooks::INVALID_WORD,
            None,
            Some(RefusalCode::Protocol),
            None,
        )
        .await;
        return Some(Loss::OfAny);
    };
    let at_ms = now_ms();
    // The sender waits for its answer, so it is still there: its ancestry
    // is read now, before anything else is asked.
    let chain = tokio::task::spawn_blocking(move || lineage::ancestry(sender?, seen_in_proc))
        .await
        .ok()
        .flatten();
    let (found, first) = match &chain {
        Some(chain) => pane_and_first(chain, mark.clone(), &shared.link).await,
        None => (Found::Unknown, None),
    };
    let pane = found.pane();
    // Whose hooks they are: the agent of the pane, or a Claude Code that
    // this agent started itself, whose session is not the pane's
    // ([`hooks::bound`]).
    let (above, sender_agent) = match (chain, first) {
        (Some(chain), Some(first)) => nearest_agent(chain, first, event.agent).await,
        _ => (hooks::bound::Above::One, None),
    };
    let inner = above == hooks::bound::Above::Apart;
    let word = hooks::audit_word(&event);
    let refusal = match pane {
        None => Some(RefusalCode::UnknownPane),
        // Never taken for the pane, whatever it says.
        Some(_) if inner => Some(RefusalCode::Barred),
        Some(_) => None,
    };
    if !record(&shared.log, word, pane, refusal, None).await {
        return found.loss_if_dropped(!inner);
    }
    if let (Some(pane), false) = (pane, inner) {
        // Whose hook it was: the session of another process than the
        // kept one's is not the pane's ([`hooks::bound::is_inner`]).
        shared
            .link
            .deliver(pane, mark, event, at_ms, sender_agent)
            .await;
    }
    found.loss()
}

/// The pane a line with this mark from a process with this ancestry is
/// for, if the core has one that is proven, with the number of its first
/// process.
async fn pane_and_first(
    chain: &[ProcessId],
    mark: PaneMark,
    link: &CoreLink,
) -> (Found, Option<u32>) {
    let Some(candidates) = link.candidates(mark).await else {
        return (Found::Unknown, None);
    };
    // Every pane it can be for has said where its first process is.
    let mut all_known = true;
    let mut roots = Vec::with_capacity(candidates.panes.len());
    for (pane, root) in candidates.panes {
        let first = match root {
            Root::Process(process) => Some(process),
            Root::Session(session) => {
                timeout(FIRST_PATIENCE, candidates.host.first_process(&session))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
            }
            // Only panes on a host have marked shells, and they are no
            // candidates.
            Root::Marked { .. } => None,
        };
        match first {
            Some(first) => roots.push((pane, first)),
            None => all_known = false,
        }
    }
    let not_proven = || match candidates.claimed {
        // It names a pane of this run, and is not seen to come from it.
        Some(pane) if candidates.claimed_here => Found::NotProven(pane),
        Some(_) => Found::Nobody,
        None if all_known => Found::Nobody,
        None => Found::Unknown,
    };
    let numbers: Vec<u32> = chain.iter().map(|process| process.number).collect();
    let Some(proven) = hooks::proven_among(&numbers, candidates.claimed, &roots) else {
        // Above two panes at once: one of them it is.
        let is_above = roots.iter().any(|(_, first)| numbers.contains(first));
        let found = if is_above {
            Found::Unknown
        } else {
            not_proven()
        };
        return (found, None);
    };
    // The first process of the pane was asked for after the ancestry was
    // read: it is the one above the sender only if that one still runs
    // under its number.
    let first = roots.iter().find(|(pane, _)| *pane == proven);
    let stands = first.filter(|(_, first)| {
        chain
            .iter()
            .any(|process| process.number == *first && process.still_runs())
    });
    match stands {
        Some((pane, first)) => (Found::Pane(*pane), Some(*first)),
        None => (Found::NotProven(proven), None),
    }
}

/// Writes the entry of a line into the log, away from the runtime, with the
/// profile of the SSH host the line came from, if it came from one. False
/// if it could not be written, or if it is a refused line of a host that
/// is only counted ([`has_entry`]).
pub(crate) async fn record(
    log: &Arc<AuditLog>,
    word: &'static str,
    pane: Option<PaneId>,
    refusal: Option<RefusalCode>,
    profile: Option<&str>,
) -> bool {
    if let (Some(code), Some(profile)) = (refusal, profile) {
        if !has_entry(log, word, code, profile, REFUSED_SPAN) {
            return false;
        }
    }
    let entry = AuditEntry {
        time: now_ms(),
        role: HOOK,
        client: HOOK_CLIENT.to_owned(),
        tool: word,
        level: None,
        pane: pane.map(|pane| pane.0),
        profile: profile.map(str::to_owned),
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: match refusal {
            Some(code) => AuditOutcome::Refused(code),
            None => AuditOutcome::Done,
        },
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    let log = Arc::clone(log);
    matches!(
        tokio::task::spawn_blocking(move || log.record(&entry)).await,
        Ok(Ok(()))
    )
}

/// Milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::MemorySeals;

    fn bash(command: &str) -> Call {
        Call {
            tool: "Bash",
            fields: vec![("command", command.to_owned())],
        }
    }

    /// Finding M4 of the third review: the checking hook read only the
    /// patterns of the reading and dropped whether it could be said which
    /// hold. With the vault locked since the start (nothing of the seals
    /// was ever read) a pattern removed outside the window could be one
    /// that holds; the gate asks every command then, and so must the hook.
    /// Before, the hook gave no decision here (`none`).
    #[tokio::test]
    async fn the_checking_hook_asks_where_it_cannot_be_said_which_patterns_hold() {
        let place = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(place.path()).unwrap());
        let locked = Checker::with_seals(Some(store.clone()), Seals::new(MemorySeals::locked()));
        assert_eq!(
            locked.judge(bash("terraform apply"), None).await,
            Verdict::ask("patterns_unknown")
        );
        // A denial stays a denial, and a file tool is not judged by
        // patterns.
        assert_eq!(
            locked.judge(bash("cat ~/.ssh/id_ed25519"), None).await,
            Verdict::deny("ssh_files")
        );
        let read = Call {
            tool: "Read",
            fields: vec![("file_path", "/srv/notes.txt".to_owned())],
        };
        assert_eq!(locked.judge(read, None).await, Verdict::NONE);

        // With the seals open and read, nothing is in doubt.
        let open = Checker::with_seals(Some(store), Seals::new(MemorySeals::open()));
        assert_eq!(
            open.judge(bash("terraform apply"), None).await,
            Verdict::NONE
        );
    }

    /// Finding SF-1 of the audit of 25 December 2026: a data directory that
    /// did not open gave the checker no store, and "no store" meant "no
    /// patterns, nothing in doubt". One byte appended to `device` took the
    /// user's own patterns from the hook. Fails where `Checker::of` makes
    /// `Checker::new(None)` of an unusable place, or `patterns` answers
    /// `PatternReading::default()` without a store.
    #[tokio::test]
    async fn the_checking_hook_asks_while_the_data_directory_does_not_open() {
        use crate::data_place::DataPlace;

        let place = tempfile::tempdir().unwrap();
        drop(Store::open(place.path()).unwrap());
        let device = place.path().join("device");
        let mut bytes = std::fs::read(&device).unwrap();
        bytes.push(b'x');
        std::fs::write(&device, bytes).unwrap();
        let unusable = DataPlace::of_program(Some(place.path()));
        assert!(unusable.unusable().is_some());
        let checker = Checker::of(&unusable);
        assert_eq!(
            checker.judge(bash("terraform apply"), None).await,
            Verdict::ask("patterns_unknown")
        );
        // A denial stays a denial.
        assert_eq!(
            checker.judge(bash("cat ~/.ssh/id_ed25519"), None).await,
            Verdict::deny("ssh_files")
        );
        // A core that was started without a place has no patterns, and
        // nothing is in doubt: as before.
        let without = Checker::of(&DataPlace::of_embedded(None));
        assert_eq!(
            without.judge(bash("terraform apply"), None).await,
            Verdict::NONE
        );
    }

    /// The same where the key or the index of the seals is gone after an
    /// opening ([`crate::seal::SealState::Unreadable`]).
    #[tokio::test]
    async fn the_checking_hook_asks_while_the_seals_do_not_read() {
        let place = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(place.path()).unwrap());
        let vault = MemorySeals::open();
        let seals = Seals::new(vault.clone());
        assert!(matches!(seals.state(), crate::seal::SealState::Open { .. }));
        vault.lock();
        vault.take_away(crate::seal::INDEX_NAME);
        vault.unlock();
        let checker = Checker::with_seals(Some(store), seals);
        assert_eq!(
            checker.judge(bash("ls"), None).await,
            Verdict::ask("patterns_unknown")
        );
    }

    /// Finding M9 of the council: one host could rotate the log of all with
    /// lines Mimir refuses.
    #[tokio::test]
    async fn refused_lines_of_a_host_are_one_entry_a_minute_and_their_number() {
        const ONE: &str = "0123456789abcdef0123456789abcdef";
        const OTHER: &str = "fedcba9876543210fedcba9876543210";
        let place = tempfile::tempdir().unwrap();
        let log = Arc::new(AuditLog::open(place.path()).unwrap());
        let busy = Some(RefusalCode::Busy);
        for _ in 0..200 {
            record(&log, hooks::INVALID_WORD, None, busy, Some(ONE)).await;
            record_check(&log, "Bash", &Verdict::NONE, None, Some(ONE)).await;
        }
        // Another host, another reason and what is taken are not held back.
        assert!(record(&log, hooks::INVALID_WORD, None, busy, Some(OTHER)).await);
        let protocol = Some(RefusalCode::Protocol);
        assert!(record(&log, hooks::INVALID_WORD, None, protocol, Some(ONE)).await);
        for _ in 0..3 {
            assert!(record(&log, "hook_stop", Some(PaneId(3)), None, Some(ONE)).await);
        }
        assert_eq!(log.recent(1000).unwrap().entries.len(), 7);
    }

    #[tokio::test]
    async fn the_number_of_refused_lines_is_written_when_their_time_is_over() {
        const ONE: &str = "0123456789abcdef0123456789abcdef";
        let place = tempfile::tempdir().unwrap();
        let log = Arc::new(AuditLog::open(place.path()).unwrap());
        let refused = |span| has_entry(&log, "hook_stop", RefusalCode::UnknownPane, ONE, span);
        assert!(refused(Duration::from_millis(200)));
        assert!(!refused(REFUSED_SPAN));
        assert!(!refused(REFUSED_SPAN));
        let mut entries = Vec::new();
        for _ in 0..200 {
            entries = log.recent(10).unwrap().entries;
            if !entries.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].tool, "hook_stop");
        assert_eq!(entries[0].profile.as_deref(), Some(ONE));
        assert_eq!(entries[0].count, Some(2));
        // The next one is a first one again.
        assert!(refused(REFUSED_SPAN));
    }

    #[test]
    fn the_socket_is_beside_the_control_socket() {
        let variable = |value: &'static str| {
            move |name: &str| (name == "XDG_RUNTIME_DIR").then(|| value.to_owned())
        };
        assert_eq!(
            socket_path(variable("/run/user/1000")),
            Some(PathBuf::from("/run/user/1000/mimir-rs/hook.sock"))
        );
        assert_eq!(
            socket_path(variable("/run/user/1000"))
                .and_then(|path| path.parent().map(Path::to_owned)),
            crate::mcp::socket_path(variable("/run/user/1000"))
                .and_then(|path| path.parent().map(Path::to_owned))
        );
        assert_eq!(socket_path(variable("relative")), None);
        assert_eq!(socket_path(|_| None), None);
    }

    #[test]
    fn a_socket_is_bound_only_in_a_private_directory_and_never_over_something() {
        let place = tempfile::tempdir().unwrap();
        let audit = place.path().join("audit");
        let open = place.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            HookListener::bind(&open.join("hook.sock"), &audit),
            Err(HookError::DirectoryNotPrivate(_))
        ));
        assert!(matches!(
            HookListener::bind(Path::new("hook.sock"), &audit),
            Err(HookError::PathNotAbsolute(_))
        ));

        let private = place.path().join("private");
        std::fs::create_dir(&private).unwrap();
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
        let taken = private.join("taken");
        std::fs::write(&taken, b"mine").unwrap();
        assert!(matches!(
            HookListener::bind(&taken, &audit),
            Err(HookError::PathExists(_))
        ));
        assert_eq!(std::fs::read(&taken).unwrap(), b"mine");

        let path = private.join("hook.sock");
        let bound = HookListener::bind(&path, &audit).expect("the socket is bound");
        assert_eq!(bound.path(), path);
        let made = std::fs::symlink_metadata(&path).unwrap();
        assert!(made.file_type().is_socket());
        assert_eq!(made.mode() & 0o777, 0o600);
        // A second one at the same place is refused, and the first stays.
        assert!(matches!(
            HookListener::bind(&path, &audit),
            Err(HookError::PathExists(_))
        ));
        assert!(path.exists());
        // Dropped, it takes its socket with it.
        drop(bound);
        assert!(std::fs::symlink_metadata(&path).is_err());
    }
}
