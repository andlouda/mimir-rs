//! Where Mimir keeps things on this machine, worked out once from the
//! environment ("Offenlegung" in `docs/SPEC.md`).
//!
//! The program takes the places for the core, the logs, the sockets and
//! what the window keeps itself (settings, list of sessions, geometry, and
//! the files of before it takes over) from [`Paths`], and the settings page lists what [`places`] makes of the
//! same [`Paths`]. So the list on the page and what the program writes come
//! from one source; a test (`tests/kept_places.rs`) runs Mimir in a fresh
//! directory and fails for every file or socket no place of the list holds.

use std::path::{Path, PathBuf};

use crate::access::{claim_socket, claim_socket_problem, SocketProblem};
use crate::layout::FILE as LAYOUT_FILE;
use crate::session_list::{taken_over_files, GEOMETRY_FILE};
use crate::settings_page::{is_file_or_beside, Place, PlaceKind};
use crate::startup::SETTINGS_FILE;
use mimir_core::instance::Instance;
use rust_i18n::t;

/// Every place this run may keep something, as the environment says.
/// `None` where the environment names none: the run then keeps nothing
/// there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Paths {
    /// The `settings.json` of before: taken over into entries at the start,
    /// read and written only by a run whose takeover failed.
    pub settings: Option<PathBuf>,
    /// The `layout.json` of before: taken over into entries and the
    /// geometry file at the start, read and written only by a run whose
    /// takeover failed.
    pub layout: Option<PathBuf>,
    /// The geometry of the window on this device, beside the `layout.json`
    /// of before.
    pub geometry: Option<PathBuf>,
    /// Where each SSH profile led the last time a pane was opened on it.
    pub last_ways: Option<PathBuf>,
    /// The directory of the entries.
    pub data: Option<PathBuf>,
    /// The vault of secrets, beside the entries.
    pub vault: Option<PathBuf>,
    /// The record of what the agents did, beside the entries.
    pub record: Option<PathBuf>,
    /// The SSH profiles of the Go version: read at the user's wish, never
    /// written.
    pub old_profiles: Option<PathBuf>,
    /// The directory of the audit log of AI clients; the log of the hooks
    /// and the log of the logins are directories in it.
    pub audit: Option<PathBuf>,
    /// The socket AI clients connect to.
    pub control_socket: Option<PathBuf>,
    /// The socket the hooks of agents on this machine send to. The sockets
    /// for the hooks on SSH hosts are beside it.
    pub hook_socket: Option<PathBuf>,
    /// The socket `ssh` asks through, with Mimir as its password helper.
    pub askpass_socket: Option<PathBuf>,
    /// The directory of the sockets of shared SSH connections.
    pub ssh_sockets: Option<PathBuf>,
    /// The directory with the manifest of the installation and the version
    /// before it. `ci/install-local.sh` writes there, Mimir only reads.
    pub installation: Option<PathBuf>,
}

impl Paths {
    /// Where every run keeps its mark until its end was clean
    /// (`crate::run_mark`): beside the geometry.
    pub fn run_marks(&self) -> Option<PathBuf> {
        let geometry = self.geometry.as_deref()?;
        Some(geometry.with_file_name(crate::run_mark::DIRECTORY))
    }

    /// Where a run leaves a report of an error of its own
    /// (`mimir_core::crash_report`): beside the marks.
    pub fn crash_reports(&self) -> Option<PathBuf> {
        let geometry = self.geometry.as_deref()?;
        Some(geometry.with_file_name(mimir_core::crash_report::DIRECTORY))
    }

    /// Where the core notes what it took over once without a vault
    /// (`mimir_core::seal::TAKEN_OVER_FILE`): beside the geometry, in the
    /// state of this device.
    pub fn rights_taken_over(&self) -> Option<PathBuf> {
        let geometry = self.geometry.as_deref()?;
        Some(geometry.with_file_name(mimir_core::seal::TAKEN_OVER_FILE))
    }

    /// The places of the instance this process is, for this environment.
    /// `variable` looks up an environment variable.
    pub fn from_environment(variable: impl Fn(&str) -> Option<String>) -> Self {
        Self::of(mimir_core::instance::current(), variable)
    }

    /// The places of an instance ([`mimir_core::instance`]) in this
    /// environment. Two instances share none of them but the files of the
    /// Go version, which Mimir only reads.
    pub fn of(instance: &Instance, variable: impl Fn(&str) -> Option<String>) -> Self {
        let absolute = |name: &str| {
            variable(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let state = instance.state(&variable);
        let runtime = instance.runtime(&variable);
        let socket = |name: &str| runtime.as_ref().map(|runtime| runtime.join(name));
        // Where the Go version of Mimir kept its SSH profiles.
        let old_profiles = absolute("XDG_CONFIG_HOME")
            .or_else(|| absolute("HOME").map(|home| home.join(".config")))
            .map(|config| config.join("mimir").join("ssh_profiles.json"));
        Self {
            settings: instance
                .configuration(&variable)
                .map(|configuration| configuration.join(SETTINGS_FILE)),
            geometry: state.as_ref().map(|state| state.join(GEOMETRY_FILE)),
            layout: state.as_ref().map(|state| state.join(LAYOUT_FILE)),
            last_ways: state
                .as_ref()
                .map(|state| state.join(mimir_core::last_ways::FILE)),
            data: instance.data(&variable),
            vault: instance.vault(&variable),
            record: instance.record(&variable),
            old_profiles,
            // The audit log beside the layout, in the state of this device.
            audit: state.map(|state| state.join("audit")),
            control_socket: socket(mimir_core::mcp::SOCKET_NAME),
            hook_socket: socket(mimir_core::hook_server::SOCKET_NAME),
            askpass_socket: socket(mimir_core::askpass::SOCKET_NAME),
            // The sockets of shared SSH connections live where the system
            // keeps what belongs to this login and goes with it.
            ssh_sockets: socket(mimir_core::ssh::CONTROL_DIRECTORY),
            installation: mimir_core::installed::directory(&variable),
        }
    }
}

/// What this run has started, of what keeps something only while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Running {
    /// The control socket and the audit log of AI clients.
    pub access: bool,
    /// The socket of the hooks, with its log and the sockets for hosts.
    pub hooks: bool,
    /// The socket of the password helper, with the log of the logins.
    pub askpass: bool,
    /// The socket of Mimir's own tmux server, if sessions are kept in tmux.
    pub tmux_socket: Option<PathBuf>,
    /// Where the list of open sessions and the arrangement of the window
    /// are kept in this run.
    pub sessions: KeptIn,
    /// Where the settings are kept in this run.
    pub settings: KeptIn,
}

/// Where a run keeps what the window keeps itself (the list of open
/// sessions with the geometry, or the settings), after the takeover of the
/// files of before at its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeptIn {
    /// Nowhere: the environment names no place, or there is no store.
    #[default]
    Nowhere,
    /// As entries (and the geometry in its file of this device).
    Entries,
    /// In the file of before, because its takeover failed in this run.
    OldFile,
}

/// The row "Where the settings are" of the settings page: the directory
/// of the setting entries, or the `settings.json` of before in a run that
/// still uses it.
pub fn settings_row(paths: &Paths, running: &Running) -> Option<PathBuf> {
    match running.settings {
        KeptIn::Entries => paths
            .data
            .as_ref()
            .map(|data| data.join(crate::settings_entries::KIND)),
        KeptIn::OldFile => paths.settings.clone(),
        KeptIn::Nowhere => None,
    }
}

/// Whether there is something at `path`, without following a link.
fn is_there(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Every place on this machine where this run keeps something, in the
/// order the settings page lists them. The settings themselves are not
/// among them when they are in the file of before: the page shows that
/// file in a row of its own ([`settings_row`]).
///
/// The files of before are looked at on the disk, as they are after the
/// takeover at the start: one that was taken over is listed by its new name
/// while it is there, one that was not and that this run does not use is
/// listed while it is there.
pub fn places(paths: &Paths, running: &Running) -> Vec<Place> {
    let mut places = Vec::new();
    let mut place = |kind: PlaceKind, path: Option<PathBuf>| {
        places.extend(path.map(|path| Place { kind, path }));
    };
    // The store keeps each kind of entry in a directory of its own.
    let kept = |kind: &str| paths.data.as_ref().map(|data| data.join(kind));
    match running.sessions {
        KeptIn::Entries => {
            place(PlaceKind::Layout, paths.geometry.clone());
            place(PlaceKind::OpenSessions, kept(crate::session_list::KIND));
        }
        KeptIn::OldFile => place(PlaceKind::Layout, paths.layout.clone()),
        KeptIn::Nowhere => {}
    }
    if running.settings == KeptIn::Entries {
        place(PlaceKind::Settings, kept(crate::settings_entries::KIND));
    }
    for (old, used) in [
        (&paths.layout, running.sessions == KeptIn::OldFile),
        (&paths.settings, running.settings == KeptIn::OldFile),
    ] {
        let Some(old) = old else {
            continue;
        };
        if !used && is_there(old) {
            place(PlaceKind::NotTakenOver, Some(old.clone()));
        }
        for file in taken_over_files(old) {
            place(PlaceKind::TakenOver, Some(file));
        }
    }
    place(PlaceKind::HostSessions, kept("host_session"));
    place(PlaceKind::PaneNames, kept(crate::pane_names::KIND));
    place(PlaceKind::Folders, kept(crate::pane_folders::FOLDER_KIND));
    place(
        PlaceKind::PaneFolders,
        kept(crate::pane_folders::MEMBER_KIND),
    );
    place(PlaceKind::PaneNumbers, kept(mimir_core::pane_numbers::KIND));
    // Which pane ran isolated (`docs/SPEC.md`, "Isolation: was über ein
    // Terminal hinaus gilt").
    place(
        PlaceKind::IsolatedPanes,
        kept(mimir_core::isolated_panes::pane_records::KIND),
    );
    place(PlaceKind::OldProfiles, paths.old_profiles.clone());
    // The known hosts of the old Mimir lie beside its profiles; Mimir only
    // reads them. Its own file holds what was taken over from there.
    place(
        PlaceKind::OldKnownHosts,
        paths
            .old_profiles
            .as_deref()
            .and_then(Path::parent)
            .map(|directory| directory.join("known_hosts")),
    );
    place(
        PlaceKind::KnownHosts,
        paths.data.as_ref().map(|data| data.join("known_hosts")),
    );
    // Mimir's SSH keys: their public entries, and the short-lived files of
    // a login with one of them (`docs/SPEC.md`, "SSH-Schlüssel").
    place(PlaceKind::SshKeys, kept(mimir_core::ssh_keys::KIND));
    place(
        PlaceKind::SshKeyLogins,
        paths
            .ssh_sockets
            .as_deref()
            .and_then(Path::parent)
            .map(|mimir| mimir.join(mimir_core::ssh_keys::RUNTIME_DIRECTORY)),
    );
    place(PlaceKind::Profiles, kept("ssh_profile"));
    place(PlaceKind::LastWays, paths.last_ways.clone());
    // How Mimir's hooks last stood on each host. The core keeps the name of
    // this kind to itself (`ssh/standing.rs`, `SEEN_KIND`); a test holds the
    // two together.
    place(PlaceKind::HostHooksSeen, kept("host_hooks_seen"));
    place(
        PlaceKind::ApprovalRules,
        kept(mimir_core::access::RULE_KIND),
    );
    place(
        PlaceKind::DangerPatterns,
        kept(mimir_core::access::DANGER_KIND),
    );
    place(
        PlaceKind::DeveloperMode,
        kept(mimir_core::access::DEVELOPER_KIND),
    );
    place(
        PlaceKind::PaneSwitches,
        kept(mimir_core::access::SWITCH_KIND),
    );
    place(
        PlaceKind::PaneLevels,
        kept(mimir_core::access::PANE_LEVEL_KIND),
    );
    place(PlaceKind::ApprovalSets, kept(mimir_core::sets::SET_KIND));
    place(
        PlaceKind::OwnPresets,
        kept(mimir_core::presets::PRESET_KIND),
    );
    place(
        PlaceKind::ActivePreset,
        kept(mimir_core::presets::ACTIVE_KIND),
    );
    // What the switch "AI may work" owes the register of this machine
    // (`docs/SPEC.md`, "Der eine Schalter", "Auch nach einem Absturz").
    place(
        PlaceKind::OpenSwitchOwed,
        kept(mimir_core::access::OPEN_SWITCH_OWED_KIND),
    );
    place(PlaceKind::PaneSets, kept(mimir_core::sets::PANE_SETS_KIND));
    place(PlaceKind::BarLists, kept(mimir_core::bar_sets::BAR_KIND));
    place(
        PlaceKind::LocalHookMode,
        kept(mimir_core::bar_sets::LOCAL_MODE_KIND),
    );
    place(
        PlaceKind::AiClients,
        kept(mimir_core::client_keys::CLIENT_KIND),
    );
    place(
        PlaceKind::AiClientKeys,
        crate::access::key_directory(paths.settings.as_deref()),
    );
    place(PlaceKind::LimitsBeside, kept(mimir_core::seal::BESIDE_KIND));
    place(
        PlaceKind::AwaitsConfirmation,
        kept(mimir_core::seal::HELD_KIND),
    );
    place(PlaceKind::KnownEntries, kept(mimir_core::seal::KNOWN_KIND));
    place(PlaceKind::RecordLevel, kept(mimir_core::record::LEVEL_KIND));
    place(PlaceKind::Device, kept("device"));
    // Beside the geometry, in every run that has a place for it.
    place(
        PlaceKind::RunLock,
        paths
            .geometry
            .as_deref()
            .map(|geometry| geometry.with_file_name(mimir_core::run_lock::LOCK_FILE)),
    );
    place(PlaceKind::RunMarks, paths.run_marks());
    place(PlaceKind::CrashReports, paths.crash_reports());
    place(PlaceKind::RightsTakenOver, paths.rights_taken_over());
    place(
        PlaceKind::VaultMarker,
        kept(mimir_core::vault_marker::MARKER_FILE),
    );
    place(
        PlaceKind::VaultEnded,
        kept(mimir_core::vault_marker::ENDED_FILE),
    );
    place(
        PlaceKind::SealsMade,
        kept(mimir_core::vault_marker::SEALS_FILE),
    );
    place(PlaceKind::Vault, paths.vault.clone());
    place(PlaceKind::Record, paths.record.clone());
    // Beside the directory of the record, and not in it.
    place(
        PlaceKind::RecordLimits,
        paths
            .record
            .as_deref()
            .map(mimir_core::record::kept_notes::place),
    );
    place(
        PlaceKind::ClaudeSettings,
        paths
            .data
            .as_deref()
            .map(mimir_core::claude_hooks::mimir_settings_path),
    );
    place(PlaceKind::Installation, paths.installation.clone());
    place(PlaceKind::TmuxSocket, running.tmux_socket.clone());
    place(PlaceKind::SshSockets, paths.ssh_sockets.clone());
    if running.access {
        place(PlaceKind::ControlSocket, paths.control_socket.clone());
        place(PlaceKind::AuditLog, paths.audit.clone());
    }
    // The core's own log needs no socket.
    place(
        PlaceKind::CoreLog,
        paths
            .audit
            .as_ref()
            .map(|audit| audit.join(mimir_core::security_log::LOG_DIRECTORY)),
    );
    place(
        PlaceKind::CoreUnwritten,
        paths
            .audit
            .as_ref()
            .map(|audit| audit.join(mimir_core::security_log::UNWRITTEN_FILE)),
    );
    if running.hooks {
        place(PlaceKind::HookSocket, paths.hook_socket.clone());
        place(
            PlaceKind::HookLog,
            paths
                .audit
                .as_ref()
                .map(|audit| audit.join(mimir_core::hook_server::LOG_DIRECTORY)),
        );
        // The sockets for the hooks on SSH hosts, in a directory beside the
        // one of this machine (`mimir_core::remote_hooks`).
        place(
            PlaceKind::HostHookSockets,
            paths
                .hook_socket
                .as_deref()
                .and_then(mimir_core::remote_hooks::sockets_of_hosts)
                .map(|directory| directory.join("hook-*.sock")),
        );
    }
    if running.askpass {
        place(PlaceKind::AskpassSocket, paths.askpass_socket.clone());
        place(
            PlaceKind::LoginLog,
            paths
                .audit
                .as_ref()
                .map(|audit| audit.join(mimir_core::askpass::LOG_DIRECTORY)),
        );
    }
    places
}

/// Whether the settings page lists `path`: in the row of the settings
/// ([`settings_row`]), or at a place of its list.
pub fn is_listed(settings: Option<&Path>, places: &[Place], path: &Path) -> bool {
    settings.is_some_and(|file| is_file_or_beside(file, path))
        || places.iter().any(|place| place.holds(path))
}

/// Binds the socket of the hooks in a directory of the user's alone, with
/// its log in `audit`. Where that cannot be done, why, in words of the system
/// or the reason alone: the run goes on without it, and the core leaves every
/// Enter of an AI client to the user ([`hooks_unheard_notice`]).
pub fn listen_for_hooks(
    socket: &Path,
    audit: &Path,
) -> Result<mimir_core::hook_server::HookListener, String> {
    use std::os::unix::fs::DirBuilderExt;

    let directory = socket.parent().unwrap_or(socket);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .map_err(|error| error.to_string())?;
    claim_socket_problem(socket).map_err(|problem| match problem {
        SocketProblem::InUse(_) => t!("notice.hooks_unheard_in_use").into_owned(),
        SocketProblem::InTheWay(_) => t!("notice.hooks_unheard_in_the_way").into_owned(),
        SocketProblem::Io { reason, .. } => reason,
    })?;
    mimir_core::hook_server::HookListener::bind(socket, audit).map_err(|error| error.to_string())
}

/// What the window says for the whole run where the hooks of this machine
/// reach nobody (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; finding
/// M4 of the review of `c481c9e0..9d07e04f`). `socket`: where it was to be;
/// `None` where the environment names no place.
pub fn hooks_unheard_notice(socket: Option<&Path>, why: &str) -> String {
    match socket {
        Some(socket) => t!(
            "notice.hooks_unheard",
            path = socket.display().to_string(),
            reason = why
        ),
        None => t!("notice.hooks_unheard_no_place"),
    }
    .into_owned()
}

/// Binds the socket of the password helper the same way, for `program` as
/// the helper. `None` if that cannot be done: the run goes on without it.
pub fn listen_for_logins(
    socket: &Path,
    audit: &Path,
    program: &Path,
) -> Option<mimir_core::askpass::AskpassListener> {
    use std::os::unix::fs::DirBuilderExt;

    let directory = socket.parent()?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .ok()?;
    claim_socket(socket).ok()?;
    mimir_core::askpass::AskpassListener::bind(socket, audit, program).ok()
}
