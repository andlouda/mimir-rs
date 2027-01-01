//! The Mimir program: one window with a workspace, and the core behind it.

use std::cell::RefCell;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    point, px, size, App, AppContext, AsyncApp, Bounds, Focusable, TitlebarOptions, Window,
    WindowBounds, WindowOptions,
};
use gpui_platform::application;
use mimir_core::access::{AccessSettings, PaneSession, SealedKind, UserChange};
use mimir_core::audit::AuditSink;
use mimir_core::claude_hooks;
use mimir_core::crash_report;
use mimir_core::data_place::DataPlace;
use mimir_core::installed::{self, Layout, WhereToLook};
use mimir_core::instance::{self, Instance};
use mimir_core::security_log::SecurityLog;
use mimir_core::ssh::SshClient;
#[cfg(feature = "hardware-key")]
use mimir_core::usb_key::UsbKey;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{Event, PaneId, Request, Response};
use mimir_ui::access::{ai_state, audit_state, key_directory, with_commands, Access, GateWork};
use mimir_ui::ai_page::{AiPageEvent, AiState};
use mimir_ui::client::CoreClient;
use mimir_ui::desktop_notice::SystemNotifier;
use mimir_ui::early_events::EarlyEvents;
use mimir_ui::ending::{self, EndSignal};
use mimir_ui::gate_changes::{
    change_bars, change_sets, lift, log_what_is_owed, say_what_came_to_nothing,
    say_what_is_not_logged,
};
use mimir_ui::hook_watch::HookWatch;
use mimir_ui::hooks_page::HooksSetup;
use mimir_ui::install_files;
use mimir_ui::isolation_marks::{self, Outcome};
use mimir_ui::layout::{Fixed, Kept, Screen, Seen, WindowState};
use mimir_ui::link_opener::{Starts, SystemLinkOpener};
use mimir_ui::only_run::OnlyRun;
use mimir_ui::pane_folders::PaneFolders;
use mimir_ui::pane_names::{PaneNames, SessionKey};
use mimir_ui::places::{
    hooks_unheard_notice, listen_for_hooks, listen_for_logins, KeptIn, Paths, Running,
};
use mimir_ui::preset_changes::{change_presets, open_preset, Owners};
use mimir_ui::preset_view::PresetsState;
use mimir_ui::run_mark::{self, RunMark};
use mimir_ui::session_list::{self, Hosts, KeepAt, TakeOver};
use mimir_ui::settings_entries::{self, SettingsEntries};
use mimir_ui::settings_page::SettingsInfo;
use mimir_ui::start_checks::{self, Screen as Display};
use mimir_ui::started_with::{self, StartEnvironment, StartedWith, VaultShut};
use mimir_ui::startup::{
    self, choose_render_path, parse_arguments, tmux_socket, Command, Graphics, Persistence,
    RenderPath, Settings,
};
use mimir_ui::terminal;
use mimir_ui::theme::TextSize;
use mimir_ui::window_bar::{close_ask, wanted, Framing, WindowBar, WindowSystem};
use mimir_ui::workspace::Ask;
use mimir_ui::workspace::{self, FirstPanes, Workspace, WorkspaceEvent};
use rust_i18n::t;
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::mpsc::{self, Receiver};
use tokio::sync::oneshot;

// The texts are the ones of the library; this makes `t!` find them here.
rust_i18n::i18n!("locales", fallback = "en");

/// Events of the core handled between two frames at most.
const EVENT_BATCH: usize = 64;
/// How long the arrangement of the window, its size and its place have to
/// stay as they are before they are written to their file.
const LAYOUT_QUIET: Duration = Duration::from_millis(300);
/// What GPUI calls the window system that lets a program say where its
/// window goes, and tells it where the window is. Wayland does neither.
const X11: &str = "X11";
/// What the gate of AI access asks of the window and the window has not
/// read yet.
const ASK_QUEUE: usize = 32;

/// The variables that tell the Vulkan loader which drivers to use: the one
/// every loader knows, and the one current loaders read first (a value
/// the user had there would otherwise win over Mimir's choice).
const VULKAN_DRIVERS: [&str; 2] = ["VK_ICD_FILENAMES", "VK_DRIVER_FILES"];
/// Exit code for wrong arguments.
const EXIT_USAGE: u8 = 2;

/// This run ends before anybody could connect and before a program started:
/// it says itself why, and the next start has nothing to say about it.
fn not_started(mark: Option<RunMark>) {
    if let Some(mark) = mark {
        mark.ended_cleanly();
    }
}

fn main() -> ExitCode {
    // First of all, in every mode of the program: a panic prints where it
    // happened and a fixed sentence, never its message, which may quote
    // what a pane showed (`mimir_core::panic_words`).
    mimir_core::panic_words::install();
    // Started as the box of a pane (`docs/SPEC.md`, "Laufzeit eines Panes"):
    // that and nothing else. Before everything below: a process leaves its
    // namespaces only while it has one thread, and one that is hardened
    // cannot set up the numbers of the user in the new one. It holds nothing
    // of Mimir's that would have to be hardened.
    if mimir_core::pane_box::is_unknown_to_mimir() {
        mimir_ui::box_words::say_that_nobody_is_heard();
    }
    if let Some(ended) = mimir_core::pane_box::run_if_asked() {
        return ExitCode::from(mimir_ui::box_words::code(&ended));
    }
    // What this process was started with, as the kernel keeps it
    // (`docs/SPEC.md`, "Womit dieser Lauf gestartet wurde"). Read before
    // the next line: a process that is not dumpable cannot read its own
    // `/proc/self/environ` any more. Nothing is done with it here.
    let at_start = StartEnvironment::read_now();
    // Before anything else, in every mode of the program (`docs/SPEC.md`,
    // "Mimirs eigener Speicher"): no other process of the user reads this
    // one's memory, and it leaves no core file.
    let hardened = mimir_core::harden::harden();
    // Started by `ssh` to hand over the key the host sent: that and nothing
    // else. It always ends well, or `ssh` would end the connection. Before
    // the password helper: a login may have the token of both in its
    // environment, and this is no question.
    if mimir_core::handed_key::helper_if_asked() {
        return ExitCode::SUCCESS;
    }
    // Started by `ssh` as its password helper (the token of a login is in
    // the environment): that and nothing else, before anything is read or
    // opened. Where the hardening did not hold, the helper gives nothing.
    if let Some(code) = mimir_core::askpass::helper_if_asked(hardened) {
        return ExitCode::from(code);
    }
    let variable = |name: &str| std::env::var(name).ok();
    rust_i18n::set_locale(mimir_ui::locale_from(variable));

    let options = match parse_arguments(std::env::args().skip(1)) {
        Ok(Command::Run(options)) => options,
        Ok(Command::Help) => {
            println!("{}", t!("cli.help"));
            #[cfg(feature = "test-mode")]
            println!("\n{}", t!("cli.help_test_mode"));
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("mimir {}", env!("CARGO_PKG_VERSION"));
            // A program built with test mode says so, with the mark the
            // release build looks for (`docs/SPEC.md`, "Testmodus").
            #[cfg(feature = "test-mode")]
            println!(
                "{} [{}]",
                t!("cli.version_test_mode"),
                mimir_ui::test_mode::MARK
            );
            return ExitCode::SUCCESS;
        }
        Ok(Command::ThirdParty) => {
            mimir_ui::built_from::print();
            return ExitCode::SUCCESS;
        }
        Ok(Command::Mcp { instance, key_file }) => return serve_agent(instance, key_file),
        Ok(Command::InstallFiles(task)) => {
            return if install_files::run(&task, variable) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        Err(argument) => {
            eprintln!("mimir: {}", t!("cli.wrong_argument", argument = argument));
            eprintln!("{}", t!("cli.help"));
            return ExitCode::from(EXIT_USAGE);
        }
    };

    // Which Mimir this is, before anything asks for a path: everything it
    // keeps, binds and starts carries the name from here on.
    if let Err(error) = instance::use_instance(options.instance.clone()) {
        let reason = startup::instance_already_fixed(&error);
        eprintln!("mimir: {}", t!("cli.cannot_start", reason = reason));
        return ExitCode::FAILURE;
    }

    // A run that cannot show a window does not start (`docs/SPEC.md`,
    // "Start ohne Anzeige"): GPUI would start without one and stay, with
    // the lock of the first Mimir, its sockets and its sessions in hand.
    // Decided here, before any of them is taken.
    let screen = start_checks::screen(variable, start_checks::answers);
    match &screen {
        Display::None => {
            eprintln!("mimir: {}", t!("cli.no_display"));
            return ExitCode::FAILURE;
        }
        Display::WaylandGone(socket) => {
            let socket = socket.display().to_string();
            eprintln!("mimir: {}", t!("cli.no_wayland_socket", socket = socket));
            return ExitCode::FAILURE;
        }
        Display::X11Gone(display) => {
            eprintln!("mimir: {}", t!("cli.no_x11_server", display = display));
            return ExitCode::FAILURE;
        }
        Display::Wayland | Display::X11 | Display::X11Instead(_) => {}
    }
    // The private directory of this login (`docs/SPEC.md`, "Start ohne
    // Laufzeitverzeichnis"): `XDG_RUNTIME_DIR` where it is usable, else a
    // directory of this user's alone in `/tmp`, made and checked here.
    // Where neither can be used the run does not start. A display is
    // there, so the refusal is said on the desktop too: started from a
    // menu, nobody reads what is printed.
    let own_user = start_checks::own_user();
    let made = || start_checks::made_fallback(Path::new(start_checks::FALLBACK_BASE), own_user);
    let runtime_place = match start_checks::runtime(variable, start_checks::look, own_user, made) {
        Ok(place) => place,
        Err((instead_of, refused)) => {
            let said = start_checks::no_runtime_at_all(&instead_of, &refused);
            eprintln!("mimir: {said}");
            start_checks::tell_desktop(&said);
            return ExitCode::FAILURE;
        }
    };
    // What the user has to be told once the window is there.
    let mut notices: Vec<String> = Vec::new();
    // A variable that names a place and is no text counts as not set; the
    // user hears that what would be kept there is not kept.
    let not_text = start_checks::not_text(|name| {
        std::env::var_os(name).is_none_or(|value| value.to_str().is_some())
    });
    if !not_text.is_empty() {
        notices.push(t!("notice.variables_not_text", variables = not_text.join(", ")).into_owned());
    }
    if let Display::X11Instead(socket) = &screen {
        let socket = socket.display().to_string();
        notices.push(t!("notice.x11_instead", socket = socket).into_owned());
    }
    if !hardened.is_whole() {
        notices.push(t!("notice.not_hardened").into_owned());
    }
    // What Mimir changes about environments because of how it was started:
    // the programs it starts inherit no `LD_PRELOAD`, `LD_AUDIT` and
    // `LD_LIBRARY_PATH`, and its own window loads no implicit Vulkan layer
    // and none the environment asks for. Here, because no other thread
    // runs yet and nothing has been started.
    let as_it_is =
        |name: &str| std::env::var_os(name).map(|value| value.to_string_lossy().into_owned());
    let mut start_plan = started_with::plan(as_it_is);
    // X11 in the place of a Wayland display that is gone: for the window
    // alone.
    let (own, for_programs) = start_checks::changes_for(&screen, as_it_is);
    start_plan.own.extend(own);
    start_plan.for_programs.extend(for_programs);
    // The fallback directory is the runtime directory for all of Mimir;
    // the programs in the panes keep what the login had.
    let (own, for_programs) = start_checks::changes_for_runtime(&runtime_place, as_it_is);
    start_plan.own.extend(own);
    start_plan.for_programs.extend(for_programs);
    // The key of an AI client belongs to `mimir mcp` alone: nothing this
    // window starts, the tmux server neither, inherits one.
    std::env::remove_var(mimir_core::client_keys::KEY_VARIABLE);
    for (name, value) in &start_plan.own {
        match value {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
    // A run that was started with code loaded into it, or that cannot tell,
    // does not open the vault, and says so for as long as it runs.
    // What holds for the whole run stays said in the window, whatever
    // else it says in between.
    let mut standing: Vec<String> = Vec::new();
    let vault_shut = at_start.vault_shut();
    let vault_is_shut = vault_shut.is_some();
    if let Some(shut) = &vault_shut {
        standing.push(shut.notice());
    }
    standing.extend(start_checks::fallback_notice(&runtime_place));
    // Every place this run keeps something, worked out once: the settings,
    // the window, the core, the logs and the sockets get theirs from here,
    // and the settings page lists what the same paths make.
    let paths = Paths::from_environment(variable);
    // Which of two Mimir keeps the list of sessions and the geometry
    // (`docs/SPEC.md`, "Zwei Mimir nebeneinander"): asked before either is
    // read, and before a file of before is taken over.
    let only_run = OnlyRun::start(&paths, mimir_core::run_lock::START_WAIT);
    notices.extend(only_run.notice());
    // Whether the runs before this one ended cleanly, and the mark of this
    // one: on the disk before a client can connect and before a program
    // starts in a pane (`mimir_ui::run_mark`). Without it Mimir starts all
    // the same and says so.
    let mut before = None;
    let mut mark_of_run = None;
    let mut no_mark = None;
    if let Some(marks) = paths.run_marks() {
        if let (true, Some(state)) = (only_run.keeps_the_window(), marks.parent()) {
            let read = run_mark::Before::read(state);
            standing.extend(read.notice());
            before = Some(read);
        }
        match RunMark::write(&marks) {
            Ok(mark) => {
                // From here on a panic leaves a report the user can read, by
                // the id of this run (`mimir_core::crash_report`).
                if let Some(reports) = paths.crash_reports() {
                    if only_run.keeps_the_window() {
                        crash_report::tidy(&reports);
                    }
                    let report = crash_report::file_of(&reports, mark.run());
                    crash_report::write_to(report, env!("CARGO_PKG_VERSION"));
                }
                mark_of_run = Some(mark);
            }
            Err(error) => no_mark = Some(error.to_string()),
        }
    } else {
        no_mark = Some(t!("notice.run_mark_no_place").into_owned());
    }
    if let Some(reason) = &no_mark {
        standing.push(run_mark::not_written_notice(reason));
    }
    // The place of the entries, found once for the whole run: the window,
    // the gate and the core are handed this one. A directory that does not
    // open is not "no directory" (`mimir_core::data_place`): the user is
    // told for as long as the window stands, and a line goes to the log.
    let place = DataPlace::of_program(paths.data.as_deref());
    let data_unusable = place.unusable().map(|unusable| {
        eprintln!("mimir: {}", unusable.log_line());
        mimir_ui::data_notice::standing(unusable)
    });
    // The store of entries, for what the window keeps itself: the settings
    // and the list of open sessions. Without it they last for the run.
    let entry_store = match &place {
        DataPlace::Open(store) => Some(Arc::clone(store)),
        DataPlace::NoPlace(_) | DataPlace::Unusable(_) => None,
    };
    if let Some(store) = &entry_store {
        // Nobody waits for it.
        drop(only_run.tidy(store.clone()));
    }
    let state = paths.geometry.as_deref().and_then(Path::parent);
    let own = [
        paths.data.clone(),
        state.map(Path::to_owned),
        paths.record.clone(),
    ];
    drop(only_run.sweep(own.into_iter().flatten().collect()));
    // Not while the data directory does not open: such a run has the
    // defaults and writes no setting anywhere.
    let settings_file =
        mimir_ui::data_notice::settings_file_of_before(&place, paths.settings.clone());
    // The settings are entries. The settings file of before is taken over
    // once; while that fails, this run reads and writes the file as before
    // and the next start tries again.
    let mut kept_settings = entry_store.clone().map(SettingsEntries::new);
    if let (Some(file), Some(entries)) = (&settings_file, &kept_settings) {
        let shown = file.display().to_string();
        // Only the run that keeps the window takes a file over: the other
        // one may be using it.
        let taken = if only_run.keeps_the_window() {
            settings_entries::take_over(file, entries)
        } else {
            TakeOver::Nothing
        };
        match taken {
            TakeOver::Nothing | TakeOver::Done { .. } => {}
            TakeOver::Damaged { reason } => notices.push(
                t!(
                    "notice.settings_not_taken_over",
                    file = shown,
                    reason = reason
                )
                .into_owned(),
            ),
            TakeOver::Failed { reason } => {
                notices.push(
                    t!(
                        "notice.settings_take_over_failed",
                        file = shown,
                        reason = reason
                    )
                    .into_owned(),
                );
                kept_settings = None;
            }
        }
    }
    // A file that is refused here is never written by this run: what the
    // user had in it would be lost.
    let mut settings_refused = place.unusable().is_some();
    let settings = match &kept_settings {
        Some(entries) => {
            // Every setting gets a file of its own to be changed by hand. A
            // store that takes nothing says so when it is read.
            let _ = entries.fill_missing();
            match entries.load() {
                Ok((settings, refused)) => {
                    for refused in refused {
                        notices.push(
                            t!(
                                "notice.setting_refused",
                                key = refused.key,
                                reason = refused.reason
                            )
                            .into_owned(),
                        );
                    }
                    settings
                }
                Err(error) => {
                    notices.push(
                        t!("notice.settings_unreadable", reason = error.to_string()).into_owned(),
                    );
                    Settings::default()
                }
            }
        }
        None => match settings_file.as_deref().map(Settings::load) {
            Some(Ok(settings)) => settings,
            Some(Err(error)) => {
                notices
                    .push(t!("notice.settings_invalid", reason = error.to_string()).into_owned());
                settings_refused = true;
                Settings::default()
            }
            None => Settings::default(),
        },
    };
    let persistence = only_run.persistence(settings.persistence);
    let rendering = options.rendering.unwrap_or(settings.rendering);
    let mut core_options = CoreOptions::from_environment();
    // What the protection of this process did, as it did it: where it did
    // not hold, the vault stays shut until the user chooses otherwise for
    // this run, and no password helper is served (`docs/SPEC.md`, "Tresor
    // ohne Schutz des Speichers").
    core_options.memory = hardened;
    core_options.vault_shut_by_start = vault_shut.as_ref().map(VaultShut::for_the_core);
    // The programs in the panes draw with what the user set, not with what
    // was set for this window.
    core_options.environment.extend(start_plan.for_programs);
    // The sockets of shared SSH connections, where the settings page says.
    core_options.ssh = paths.ssh_sockets.clone().map(SshClient::for_user);
    // Which OpenSSH the `ssh` of this machine is, asked once: an old one
    // lacks what part of Mimir leans on, and without a word about it that
    // only shows as something that does not happen (`mimir_ui::ssh_version`).
    if let Some(ssh) = &core_options.ssh {
        notices.extend(mimir_ui::ssh_version::notice(ssh.local_version()));
    }
    // What the core keeps lives with the data of the user's programs, and
    // the keys it offers for a profile are looked for where ssh has them.
    core_options.data = paths.data.clone();
    core_options.place = Some(place.clone());
    core_options.last_ways = paths.last_ways.clone();
    core_options.rights_taken_over = paths.rights_taken_over();
    core_options.home = variable("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    core_options.ssh_directory = variable("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".ssh"));
    // Where the Go version of Mimir kept its SSH profiles. The core reads
    // the file when the user asks for the import, and never writes it.
    core_options.go_profiles = paths.old_profiles.clone();
    // An instance with a name may copy the profiles of the user's own
    // Mimir, on the user's wish on the settings page.
    let production = (!instance::current().is_production())
        .then(|| Instance::PRODUCTION.data(variable))
        .flatten();
    core_options.production_data = production.clone();
    // Its known hosts lie beside them, read the same way.
    core_options.go_known_hosts = core_options
        .go_profiles
        .as_deref()
        .and_then(|profiles| profiles.parent())
        .map(|directory| directory.join("known_hosts"));
    // Mimir's own file of known hosts, with what the user took over from
    // the old Mimir: in its data, and read by `ssh` beside the user's own
    // (`docs/SPEC.md`, "Übernahme aus der Go-Version"). A path `ssh` could
    // not take as it is meant is not given to it, and no import writes
    // there.
    let own_known_hosts = core_options
        .data
        .as_deref()
        .map(|data| data.join("known_hosts"))
        .filter(|file| mimir_core::ssh::SshClient::takes_path(file));
    if let Some(ssh) = &mut core_options.ssh {
        ssh.own_known_hosts = own_known_hosts.clone();
    }
    // The vault of secrets: beside the entries, never among them.
    core_options.vault = paths.vault.clone();
    // The record of what the agents did: beside the entries and the vault,
    // never among them, and on this device only.
    core_options.record = paths.record.clone();
    // What the panes on this machine run in (`docs/SPEC.md`, "Laufzeit eines
    // Panes"): boxes made by this very program, and what the user set.
    // Whether the machine makes any is asked when the first pane opens. Always
    // given, also where nobody can tell the path of this program: a pane is
    // then refused with that reason, and never opens without a box for it
    // (finding N8).
    let program = std::env::current_exe().unwrap_or_default();
    let boxes = mimir_core::pane_box::Boxes::new(program, variable);
    core_options.boxes = Some(Arc::new(boxes));
    mimir_core::pane_box::remove_what_boxes_left();
    core_options.pane_runtime = settings.pane_runtime;
    // The helpers Mimir starts itself, found now and for the whole run, before
    // a program runs in a pane; and which of them, or this program, the user
    // could replace.
    let mut replaceable = mimir_core::helpers::settle();
    replaceable.extend(
        std::env::current_exe()
            .ok()
            .filter(|program| mimir_core::who_writes::user_can_replace(program)),
    );
    // A box holds their files, and no link that leads to one.
    let mut loose = replaceable.clone();
    loose.retain(|program| mimir_core::who_writes::link_the_user_can_move(program).is_some());
    // The hardware key at a USB port, as a way into the vault. A run that
    // a test drives gets none unless the test asks for it. A build without
    // the feature has none either: the core then answers "unavailable", and
    // the vault page says that this build is without hardware keys.
    #[cfg(feature = "hardware-key")]
    if options.reaches_hardware_key() {
        core_options.hardware_key = Some(Box::new(UsbKey::new()));
    }
    // The keyring of the desktop session, as the second source of secrets
    // a profile may name (`docs/SPEC.md`, "Der System-Schlüsselbund als
    // zweite Quelle"). Nothing is asked of it here: whether one answers is
    // found out when a page asks, and a desktop without one simply has no
    // such source. A run that a test drives gets none: the user's keyring
    // is not the test's.
    #[cfg(feature = "system-keyring")]
    {
        if !options.is_driven_by_a_test() {
            core_options.keyring = Some(Box::new(
                mimir_core::keyring_system::SystemKeyring::of_session(),
            ));
        }
    }
    // logind on the system bus says when the screen is locked or the
    // machine goes to sleep, and the screen saver of the desktop on the
    // session bus when it locks the screen; the core locks the vault then. A
    // run that a test drives does not listen: the user's own screen lock is
    // not the test's.
    if !options.is_driven_by_a_test() {
        use mimir_core::screen_lock::ScreenLockBus;
        core_options.screen_lock_bus = Some(ScreenLockBus::System);
        core_options.screen_saver_bus = Some(ScreenLockBus::Session);
    }
    // Only a run a test drives reads another configuration of `ssh`, and
    // only a program built with test mode can be such a run.
    if let (Some(ssh), Some(config)) = (&mut core_options.ssh, options.ssh_config_of_a_test()) {
        ssh.config = Some(config.to_owned());
    }
    let data_directory = core_options.data.clone();
    // The settings files of Claude Code the page "Hooks" shows: Mimir's
    // own beside its data, and the user's in the home directory.
    let claude_settings = data_directory
        .as_deref()
        .map(claude_hooks::mimir_settings_path);
    let user_claude_settings = core_options
        .home
        .as_deref()
        .map(claude_hooks::user_settings_path);
    // The audit log, for the AI clients and the hooks alike.
    let audit_directory = paths.audit.clone();
    // The socket the hooks of agents in the panes on this machine send to.
    // A run that cannot offer it goes on without it: what agents do is
    // then read from their session files alone, and the window says so. Beside
    // another Mimir the hooks reach that one.
    let hook_socket = match (&paths.hook_socket, &audit_directory) {
        (Some(socket), Some(audit)) => listen_for_hooks(socket, audit),
        _ => Err(String::new()),
    };
    if let (Err(why), true) = (&hook_socket, only_run.keeps_the_window()) {
        let place = audit_directory.as_ref().and(paths.hook_socket.as_deref());
        standing.push(hooks_unheard_notice(place, why));
    }
    core_options.hooks = hook_socket.ok();
    // The core's own log needs no socket: every run that has a place for logs
    // has it. Where it cannot be written, the window says how much is missing.
    let core_log = audit_directory
        .as_deref()
        .map_or_else(SecurityLog::default, SecurityLog::open);
    core_options.security_log = core_log.clone();
    let hooks_running = core_options.hooks.is_some();
    // The socket of Mimir as the password helper of `ssh`, with this very
    // program as the helper. A run that cannot offer it goes on without it:
    // `ssh` then asks for every password in the pane. A run whose memory is
    // not protected offers none at all: the core would not serve it.
    core_options.askpass = match (
        &paths.askpass_socket,
        &audit_directory,
        std::env::current_exe().ok(),
    ) {
        _ if !hardened.is_whole() => None,
        (Some(socket), Some(audit), Some(program)) => listen_for_logins(socket, audit, &program),
        _ => None,
    };
    let askpass_running = core_options.askpass.is_some();
    let mut software = false;
    match choose_render_path(rendering, &Graphics::detect(Path::new("/"))) {
        Ok(RenderPath::Gpu) => {}
        Ok(RenderPath::FaultyGpu) => notices.push(t!("notice.faulty_gpu").into_owned()),
        Ok(RenderPath::Software { driver }) => {
            // The choice is for this window only: programs in the panes keep
            // what the user had set. No other thread runs yet.
            for name in VULKAN_DRIVERS {
                core_options
                    .environment
                    .push((name.to_owned(), variable(name)));
                std::env::set_var(name, &driver);
            }
            software = true;
        }
        Err(_) => {
            eprintln!("mimir: {}", t!("cli.no_software_driver"));
            not_started(mark_of_run);
            return ExitCode::FAILURE;
        }
    }

    // A browser the user opens a link with is started like a program of a
    // pane, not with what was set for this window. A run that a test drives
    // starts none.
    let starts = Starts::in_run(&options);
    let link_opener = SystemLinkOpener::new(starts, core_options.environment.clone());

    // The core has threads of its own; the interface keeps the main thread.
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("mimir-core")
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!(
                "mimir: {}",
                t!("cli.cannot_start", reason = error.to_string())
            );
            not_started(mark_of_run);
            return ExitCode::FAILURE;
        }
    };
    let (core, events) = {
        let _inside = runtime.enter();
        Core::start(core_options)
    };

    // A signal to end the program ends it the same way as closing the
    // window: the programs in the panes are ended and nothing is left
    // behind. The same one again ends it at once, whatever that still waits
    // for.
    let (quit, quit_receiver) = mpsc::channel(1);
    let (asked, asked_receiver) = mpsc::channel(4);
    for (kind, ends) in [
        (SignalKind::terminate(), EndSignal::Terminate),
        (SignalKind::interrupt(), EndSignal::Interrupt),
        (SignalKind::hangup(), EndSignal::HangUp),
    ] {
        let asked = asked.clone();
        runtime.spawn(async move {
            let Ok(mut signals) = signal(kind) else {
                return;
            };
            while signals.recv().await.is_some() {
                let _ = asked.try_send((ends, std::time::Instant::now()));
            }
        });
    }
    drop(asked);
    runtime.spawn(ending::obey_signals(
        asked_receiver,
        move || {
            let _ = quit.try_send(());
        },
        // The mark of this run stays, and the next start says so.
        move || mimir_core::end_now(),
    ));

    // The access of AI clients: the gate, its log and its socket. Access is
    // off until the user switches it on; a run that cannot offer it says
    // why and goes on without it.
    let (asks, asks_receiver) = mpsc::channel(ASK_QUEUE);
    let access = match (paths.control_socket.clone(), audit_directory) {
        (Some(socket), Some(log)) => {
            let _inside = runtime.enter();
            Access::start_with_core(asks, &log, &socket, core.clone()).map(Arc::new)
        }
        _ => Err(t!("notice.ai_no_place").into_owned()),
    };
    // Why AI clients cannot connect in this run, if they cannot: the page
    // about AI says it. It is no failure of the program, so the window
    // opens without a notice about it.
    let (access, ai_unavailable) = match access {
        Ok(access) => (Some(access), String::new()),
        Err(reason) => (None, reason),
    };
    // What the log of AI clients is owed and cannot write is counted with the
    // lines of Mimir's own log.
    if let Some(access) = &access {
        core_log.counts_for(&access.log);
    }
    // The role `test` is a client's only in a run in test mode: on the
    // socket of the program the user works with, nothing is a test.
    #[cfg(feature = "test-mode")]
    if let (Some(access), Some(_)) = (&access, &options.test_socket) {
        access.gate.admit_test_clients();
    }

    // The approval rules are entries in the same store as the profiles. If
    // it cannot be opened, nothing is allowed for good in this run: every
    // call asks.
    // What grants rights counts only with its seal, kept in the vault of
    // the core (`docs/SPEC.md`, "Siegel über Einträge, die Rechte geben
    // oder etwas verbergen").
    let seals = core.seals();
    if let Some(access) = &access {
        access.gate.use_seals(seals.clone());
    }
    // The gate is handed the place as it stands: one that does not open
    // puts everything strict in doubt (`Gate::use_place`).
    if let Some(access) = &access {
        access.gate.use_place(&place);
        if let Some(directory) = key_directory(paths.settings.as_deref()) {
            access.gate.use_key_files(directory);
        }
    }

    // What the user changes about that access is written on a thread of its
    // own, never on the window's: the log may be locked by another Mimir. A
    // system that gives no thread gives no window either.
    let gate_work = match GateWork::start() {
        Ok(work) => Arc::new(work),
        Err(error) => {
            eprintln!(
                "mimir: {}",
                t!("cli.cannot_start", reason = error.to_string())
            );
            not_started(mark_of_run);
            return ExitCode::FAILURE;
        }
    };
    let gate_work_at_the_end = gate_work.clone();
    // What the user took away while the vault was locked, in a run that
    // ended before the vault opened: its seals go now, if the vault is
    // open. One run does this, the one that keeps the window.
    if let (true, Some(access)) = (only_run.keeps_the_window(), &access) {
        gate_work.settle(&access.gate, || {});
        // And the log hears that a preset of the last run ended with it.
        let gate = Arc::clone(&access.gate);
        gate_work.push(move || gate.log_ended_preset());
    }

    let access_at_the_end = access.clone();

    // The names the user gives panes are entries in the same store. If it
    // cannot be opened, a name lasts for the run.
    let pane_names = match &place {
        DataPlace::Open(store) => Some(PaneNames::new(Arc::clone(store))),
        DataPlace::NoPlace(_) | DataPlace::Unusable(_) => None,
    };
    // So are the folders of the sidebar and which pane is in which. If it
    // cannot be opened, a folder lasts for the run.
    let pane_folders = match &place {
        DataPlace::Open(store) => Some(PaneFolders::new(Arc::clone(store))),
        DataPlace::NoPlace(_) | DataPlace::Unusable(_) => None,
    };

    // Test mode: a socket on which a test drives the program. Only a
    // program built with test mode has this code (`docs/SPEC.md`,
    // "Testmodus"); the opening is a line of the audit log.
    #[cfg(feature = "test-mode")]
    let driven = match &options.test_socket {
        Some(path) => {
            let _inside = runtime.enter();
            match mimir_ui::test_mode::open(path, core.clone(), access.clone()) {
                Ok(driven) => Some(driven),
                Err(error) => {
                    eprintln!(
                        "mimir: {}",
                        t!("cli.no_test_socket", reason = error.to_string())
                    );
                    not_started(mark_of_run);
                    return ExitCode::FAILURE;
                }
            }
        }
        None => None,
    };
    #[cfg(feature = "test-mode")]
    let (control, questions_receiver) = match driven {
        Some(driven) => (Some(driven.server), Some(driven.questions)),
        None => (None, None),
    };
    // What the last run left of the window: the list of open sessions as
    // entries, and the geometry of this device in its file, which names
    // the panes by the ids of those entries. The window has nothing to do
    // with sessions, so the geometry is there for it also when no sessions
    // are kept; the arrangement in it is then not used and stays as it is.
    //
    // The `layout.json` of before is taken over once. While that fails,
    // this run reads and writes that file as before, and the next start
    // tries again. What is wrong in the part about the window is dropped
    // without a word and never keeps the window from opening. An
    // arrangement that cannot be read is said, and the window opens where
    // it was all the same.
    let old_layout = paths.layout.clone();
    let geometry_file = paths.geometry.clone();
    // The sessions whose entry says they were not isolated, with the ids of
    // those entries (filled below where sessions are kept as entries).
    let mut held_sessions = std::collections::HashMap::new();
    // What the seals say of the remembered sessions beyond their entries:
    // one a seal keeps isolated stays so where its entry is gone (the
    // third review of 22 December 2026, M6). Read at the start, before
    // the gate is first asked.
    let mut isolated_by_seal = mimir_core::access::IsolatedBySeal::default();
    if place.unusable().is_some() {
        // Which session a seal or an entry keeps isolated cannot be read:
        // none without a pane is named to a client, from the first moment.
        isolated_by_seal = mimir_core::access::IsolatedBySeal::Unknown;
    }
    let (keep_at, (mut kept, refused)) = match (&geometry_file, &entry_store) {
        // Beside another Mimir nothing of the window is read or written.
        _ if !only_run.keeps_the_window() => (None, (Kept::default(), None)),
        // Nor while the data directory does not open: the list of sessions
        // is in it. The file of before is not read in its place (anybody
        // of the user's can put one there, and it would say which session
        // is not isolated), and nothing is written that the next start
        // would take over above the entries.
        _ if place.unusable().is_some() => (None, (Kept::default(), None)),
        (Some(geometry), Some(store)) => {
            // Which session is on which host is the core's to know; it is
            // asked anew at every write.
            let data = place.clone();
            let hosts: Hosts = Arc::new(move || {
                mimir_core::remembered_host_sessions(&data)
                    .into_iter()
                    .map(|remembered| (remembered.session, remembered.profile))
                    .collect::<std::collections::HashMap<_, _>>()
            });
            let taken = match &old_layout {
                Some(old) => session_list::take_over(old, geometry, store, &hosts()),
                None => TakeOver::Nothing,
            };
            match (taken, &old_layout) {
                (TakeOver::Failed { reason }, Some(old)) => {
                    notices.push(
                        t!(
                            "notice.layout_take_over_failed",
                            file = old.display().to_string(),
                            reason = reason
                        )
                        .into_owned(),
                    );
                    (Some(KeepAt::OldFile(old.clone())), Kept::load(old))
                }
                (taken, _) => {
                    if let (TakeOver::Damaged { reason }, Some(old)) = (taken, &old_layout) {
                        notices.push(
                            t!(
                                "notice.layout_not_taken_over",
                                file = old.display().to_string(),
                                reason = reason
                            )
                            .into_owned(),
                        );
                    }
                    // Every entry the window writes is sealed by the rule of
                    // the seals; nothing writes what they make of one.
                    let at = KeepAt::Sealed {
                        geometry: geometry.clone(),
                        store: store.clone(),
                        hosts,
                        seals: seals.clone(),
                    };
                    // What the list says, as it says it: a session not
                    // isolated there comes back so, and the gate keeps its
                    // pane from clients until its entry's seal reads
                    // (`Gate::hold_pane`, through the workspace).
                    held_sessions = session_list::not_isolated_entries(store.as_ref());
                    if let Some(notice) = session_list::unreadable_notice(store.as_ref()) {
                        notices.push(notice);
                    }
                    isolated_by_seal = mimir_core::access::isolated_by_seal(&seals, store.as_ref());
                    (Some(at), session_list::load(geometry, Some(store.as_ref())))
                }
            }
        }
        // Without the store no session can be named by an entry: the file
        // of before, as before.
        _ => match &old_layout {
            Some(old) => (Some(KeepAt::OldFile(old.clone())), Kept::load(old)),
            None => (None, (Kept::default(), None)),
        },
    };
    // What the last run left, as this run knows it: a file whose
    // arrangement was refused holds something this run would not write, and
    // is written anew at the first look.
    let written = refused.is_none().then(|| kept.clone());
    // The sessions a run beside this one's isolated are not in the list.
    if keep_at.is_some() {
        match mimir_core::isolated_host_sessions(&place) {
            Some(isolated) => session_list::isolate_also(&mut kept, isolated),
            // It cannot be said which: every session the list names.
            None => session_list::isolate_all(&mut kept),
        }
    }
    // The sessions that list names, whatever it says of each, with those
    // that have an entry: a session from before this run that is not among
    // them begins isolated (finding SO-1). Only where a list is kept.
    let named_sessions = keep_at.is_some().then(|| {
        let mut named = session_list::named_sessions(&kept);
        named.extend(held_sessions.keys().cloned());
        named
    });
    if let Some(error) = &refused {
        notices.push(t!("notice.layout_invalid", reason = error.to_string()).into_owned());
    }
    // Every place where this run keeps something, for the settings page:
    // nobody should have to search the disk to know. Worked out from the
    // same paths the run writes to.
    let tmux_place = if persistence == Persistence::Tmux {
        std::fs::metadata("/proc/self")
            .ok()
            .map(|own| tmux_socket(variable, own.uid()))
    } else {
        None
    };
    // Where the window's own things are kept in this run: as entries, in
    // the files of before (while their takeover fails), or nowhere.
    let running = Running {
        access: access.is_some(),
        hooks: hooks_running,
        askpass: askpass_running,
        tmux_socket: tmux_place,
        sessions: match &keep_at {
            Some(KeepAt::Entries { .. } | KeepAt::Sealed { .. }) => KeptIn::Entries,
            Some(KeepAt::OldFile(_)) => KeptIn::OldFile,
            None => KeptIn::Nowhere,
        },
        settings: match (&kept_settings, &settings_file) {
            (Some(_), _) => KeptIn::Entries,
            (None, Some(_)) => KeptIn::OldFile,
            (None, None) => KeptIn::Nowhere,
        },
    };
    let places = mimir_ui::places::places(&paths, &running);
    let settings_row = mimir_ui::places::settings_row(&paths, &running);
    // What the page "Hooks" works with. Mimir's hook is the program beside
    // this one. A write of hooks is one entry of the audit log; without a
    // log in this run the page writes nothing.
    let hooks_setup = HooksSetup {
        mimir_file: claude_settings,
        user_file: user_claude_settings,
        hook_program: std::env::current_exe()
            .ok()
            .and_then(|program| claude_hooks::hook_program_path(&program)),
        compared: None,
        put_back: false,
        audit: access
            .as_ref()
            .map(|access| access.log.clone() as Arc<dyn AuditSink>),
    };
    // The record of the installation is read now and never again in this run:
    // an agent may write it, as it may write the program.
    let installation = Layout::of(variable).map(WhereToLook::of_this_process);
    let hook_watch = hooks_setup
        .hook_program
        .clone()
        .zip(installation.as_ref())
        .map(|(program, place)| {
            let record = installed::recorded(place, &program);
            Arc::new(HookWatch::new(program, record))
        });
    let start = Start {
        core: core.clone(),
        events,
        notices,
        #[cfg(feature = "test-mode")]
        questions: questions_receiver,
        asks: asks_receiver,
        access,
        gate_work,
        ai_unavailable,
        core_log,
        quit: quit_receiver,
        fixed: options.fixed_window(),
        test_interface: options.is_driven_by_a_test(),
        persistence,
        beside: !only_run.keeps_the_window(),
        software,
        settings_info: SettingsInfo {
            file: settings_row,
            rendering,
            software,
            persistence,
            places,
            instance: instance::current().name().map(str::to_owned),
            production,
            installation,
            replaceable,
            loose,
            started_with: StartedWith {
                last_end: before.as_ref().map(|before| before.end),
                crash_reports: paths.crash_reports().as_deref().map(run_mark::reports_row),
                no_mark,
                ..StartedWith::gather(&at_start, this_program(), arguments_given())
            },
        },
        no_window: Arc::default(),
        before,
        standing,
        vault_is_shut,
        text_size: settings.text_size,
        window_bar: settings.window_bar,
        settings_refused,
        keep_at,
        kept_settings,
        written,
        held_sessions,
        isolated_by_seal,
        data_unusable,
        named_sessions,
        kept,
        pane_names,
        hooks_setup,
        hook_watch,
        pane_folders,
        link_opener,
    };

    // Whether the window opened: a run that ends without one did not do
    // what it was started for, and says so with its exit code.
    let no_window_at_the_end = start.no_window.clone();
    application().run(move |cx: &mut App| {
        workspace::init(cx);
        // Before the layout is written the last time: what fails from here
        // on, nobody hears of in this run.
        cx.on_app_quit(|_| {
            mimir_core::writing::end_begins();
            async {}
        })
        .detach();
        cx.spawn(async move |cx: &mut AsyncApp| run(cx, start).await)
            .detach();
    });

    mimir_core::writing::end_begins();
    // The window is gone and its last picture is written: a Mimir started
    // now keeps the window, while the programs here are still ending.
    drop(only_run);
    // Auto mode of the panes ends with the run, and the log says so.
    if let Some(access) = &access_at_the_end {
        let gate = Arc::clone(&access.gate);
        gate_work_at_the_end.push(move || gate.end_auto_with_the_run());
    }
    // What the user changed last about the access of clients is written.
    if let Some(access) = &access_at_the_end {
        gate_work_at_the_end.log_what_is_owed(&access.gate);
    }
    let written = gate_work_at_the_end.done_within(ending::CHANGES_DEADLINE);

    // No client is left connected and no socket is left behind; then the
    // programs in the panes end. Each has a deadline of its own: a host that
    // does not answer does not keep the program here, and clients that do
    // not go never keep the core from ending. What has not ended by then
    // ends with the process; sessions in tmux go on either way.
    let mut steps: Vec<(Duration, ending::Step)> = Vec::new();
    if let Some(access) = access_at_the_end {
        let close = async move { access.close().await };
        steps.push((ending::CLIENTS_DEADLINE, Box::pin(close)));
    }
    #[cfg(feature = "test-mode")]
    {
        if let Some(control) = control {
            let close = async move { control.close().await };
            steps.push((ending::TEST_DEADLINE, Box::pin(close)));
        }
    }
    steps.push((ending::CORE_DEADLINE, Box::pin(core.stop())));
    let ended = runtime.block_on(ending::each_in_time(steps));
    // Dropped, the runtime would wait for every thread that reads or
    // writes a file, without end.
    let until = std::time::Instant::now() + ending::THREADS_DEADLINE;
    runtime.shutdown_timeout(ending::THREADS_DEADLINE);
    let nothing_lost = ending::nothing_lost(until);
    // The last thing a clean end does. What was cut off or not written
    // leaves the mark, and the next start says so.
    if let (true, Some(mark)) = (written && ended && nothing_lost, mark_of_run) {
        mark.ended_cleanly();
    }
    if no_window_at_the_end.load(std::sync::atomic::Ordering::SeqCst) {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// What the interface gets from `main` once it runs.
struct Start {
    /// Set when the window could not be opened.
    no_window: Arc<std::sync::atomic::AtomicBool>,
    /// What holds for the whole run and stays said in the window.
    standing: Vec<String>,
    /// The marks of runs that did not end cleanly: they go once the window
    /// is open, which says so.
    before: Option<run_mark::Before>,
    /// The start shut the vault for this run.
    vault_is_shut: bool,
    core: Core,
    events: Receiver<Event>,
    notices: Vec<String>,
    /// What the test socket asks of the window, in a run a test drives.
    #[cfg(feature = "test-mode")]
    questions: Option<Receiver<mimir_ui::test_mode::Question>>,
    /// What the gate of AI access asks of the window.
    asks: Receiver<Ask>,
    /// The access of AI clients, if this run can offer it.
    access: Option<Arc<Access>>,
    /// Writes down what the user changes about it.
    gate_work: Arc<GateWork>,
    /// Why it cannot, if it cannot.
    ai_unavailable: String,
    /// What Mimir itself logs, and how much of it could not be written.
    core_log: SecurityLog,
    /// Gets a message when a signal asks the program to end.
    quit: Receiver<()>,
    /// What a test fixed about the window: where it opens, and how large
    /// if the test says so. Nothing outside test mode.
    fixed: Fixed,
    /// Whether a test drives this run: never in a program without test
    /// mode.
    test_interface: bool,
    /// What keeps the programs of the panes alive.
    persistence: Persistence,
    /// Another Mimir keeps the window: the sessions are that one's.
    beside: bool,
    /// Whether the window is drawn by the processor.
    software: bool,
    /// What the settings page says about this installation.
    settings_info: SettingsInfo,
    /// How large the text is, as the settings file says.
    text_size: TextSize,
    /// Who draws the bar of the window, as the settings say.
    window_bar: WindowBar,
    /// Whether the settings file was refused at the start. Then a text size
    /// the user chooses is not written into it.
    settings_refused: bool,
    /// Where the arrangement of the panes and the place of the window are
    /// kept between runs, if anywhere.
    keep_at: Option<KeepAt>,
    /// The settings as entries, if the text size is kept there.
    kept_settings: Option<SettingsEntries>,
    /// What the last run left there.
    kept: Kept,
    /// What the file holds, as far as this run knows.
    written: Option<Kept>,
    /// The remembered sessions whose entry says they were not isolated:
    /// name to the id of that entry. Their panes wait for its seal.
    held_sessions: std::collections::HashMap<String, String>,
    /// The remembered sessions a seal keeps isolated while their entry is
    /// gone or says otherwise, or that nothing can be told of them yet.
    isolated_by_seal: mimir_core::access::IsolatedBySeal,
    /// The data directory does not open: what the window says about it for
    /// as long as it runs (`mimir_ui::data_notice`).
    data_unusable: Option<String>,
    /// The sessions the kept list names, where this run keeps one.
    named_sessions: Option<std::collections::BTreeSet<String>>,
    /// Where the names of panes are kept, if anywhere.
    pane_names: Option<PaneNames>,
    /// What the page "Hooks" works with.
    hooks_setup: HooksSetup,
    hook_watch: Option<Arc<HookWatch>>,
    /// Where the folders of the sidebar are kept, if anywhere.
    pane_folders: Option<PaneFolders>,
    /// Opens the addresses the user chooses.
    link_opener: SystemLinkOpener,
}

/// What this run keeps of the window (the list of sessions and the
/// geometry), and what it knows of what is written.
struct Keeping {
    /// Where it is kept.
    at: KeepAt,
    /// Whether the arrangement of the panes is kept. Only sessions can be
    /// put back, so without them it is not: the arrangement an earlier run
    /// left in the file then stays there as it is.
    arrangement: bool,
    /// What a test fixed about the window. It is not the user's and is
    /// never written.
    fixed: Fixed,
    /// Whether the window system says where the window is.
    places: bool,
    /// What the file is to hold, as of the last look.
    now: Kept,
    /// What the file holds, as far as this run knows.
    written: Option<Kept>,
}

impl Keeping {
    /// Looks at the workspace and at its window, and says what the file is
    /// to hold now.
    fn look(&mut self, workspace: &Workspace, window: &Window, cx: &App) -> Kept {
        if self.arrangement {
            self.now.layout = Some(workspace.layout_snapshot(cx));
        }
        // The agent panel is the user's with or without sessions.
        self.now.panel = workspace.agent_panel_place();
        let seen = seen_now(window, self.places);
        self.now.window = self.now.window.seen(seen, self.fixed);
        self.now.clone()
    }
}

/// What the window says about itself right now. `places` says whether the
/// window system tells where a window is.
fn seen_now(window: &Window, places: bool) -> Seen {
    let state = if window.is_fullscreen() {
        WindowState::Fullscreen
    } else if window.is_maximized() {
        WindowState::Maximized
    } else {
        WindowState::Windowed
    };
    // The bounds without what a window may draw around itself. Only those
    // of a window that is neither maximised nor fullscreen are used: of the
    // others GPUI says the size to come back to under Wayland and the size
    // of the display under X11.
    let bounds = window.inner_window_bounds().get_bounds();
    Seen {
        shown: window.is_visible(),
        state,
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
        position: places.then(|| (f32::from(bounds.origin.x), f32::from(bounds.origin.y))),
    }
}

/// `mimir mcp`: serves one agent on standard input and output until its
/// input ends, and hands its calls to the running Mimir. No window, no
/// core and nothing printed but the answers: the output belongs to the
/// protocol, and neither arguments nor pane content may reach a log.
///
/// The key it says hello with comes from `key_file`, else from the
/// environment (`mimir_core::client_keys::KEY_VARIABLE`), and is read anew
/// for every connection.
fn serve_agent(named: Option<Instance>, key_file: Option<PathBuf>) -> ExitCode {
    mimir_core::mcp::leave_the_group_of_the_agent();
    // Without a name on the command line it is the Mimir whose pane this
    // runs in. A name in the environment that is none is an error, never
    // the user's own Mimir.
    let variable = |name: &str| std::env::var(name).ok();
    let instance = match named.map_or_else(|| Instance::of_pane(variable), Ok) {
        Ok(instance) => instance,
        Err(error) => {
            eprintln!("mimir: {}", startup::not_an_instance_name(&error));
            return ExitCode::from(EXIT_USAGE);
        }
    };
    if let Err(error) = instance::use_instance(instance) {
        let reason = startup::instance_already_fixed(&error);
        eprintln!("mimir: {}", t!("cli.cannot_start", reason = reason));
        return ExitCode::FAILURE;
    }
    // The same private directory the window uses: `XDG_RUNTIME_DIR`, or
    // the fallback where that is not usable. Here it is only looked at,
    // never made: the running Mimir made it.
    let own_user = start_checks::own_user();
    let looked = || {
        let fallback =
            start_checks::fallback_path(Path::new(start_checks::FALLBACK_BASE), own_user);
        start_checks::checked_fallback(&fallback, start_checks::look, own_user)
    };
    let runtime = start_checks::runtime(variable, start_checks::look, own_user, looked)
        .ok()
        .map(|place| place.directory().display().to_string());
    let with_runtime = move |name: &str| {
        if name == "XDG_RUNTIME_DIR" {
            runtime.clone()
        } else {
            std::env::var(name).ok()
        }
    };
    let connect = || match mimir_core::mcp::socket_path(&with_runtime) {
        Some(path) => mimir_core::mcp::SocketConnection::connect(&path),
        None => Err(std::io::ErrorKind::NotFound.into()),
    };
    let input = std::io::BufReader::new(std::io::stdin());
    let key = move || {
        let variable = std::env::var(mimir_core::client_keys::KEY_VARIABLE).ok();
        mimir_core::client_keys::for_client(key_file.as_deref(), variable.as_deref())
    };
    match mimir_core::mcp::serve_with_key(input, std::io::stdout().lock(), connect, key) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// Opens the window and hands the core's events to its workspace until
/// either is gone.
async fn run(cx: &mut AsyncApp, start: Start) {
    let Start {
        no_window,
        before,
        standing,
        vault_is_shut,
        core,
        mut events,
        mut notices,
        #[cfg(feature = "test-mode")]
        questions,
        mut asks,
        access,
        gate_work,
        ai_unavailable,
        core_log,
        mut quit,
        fixed,
        test_interface,
        persistence,
        beside,
        software,
        settings_info,
        text_size,
        window_bar,
        settings_refused,
        keep_at,
        kept_settings,
        kept,
        written,
        held_sessions,
        isolated_by_seal,
        data_unusable,
        named_sessions,
        pane_names,
        hooks_setup,
        hook_watch,
        pane_folders,
        link_opener,
    } = start;
    // Drawn in software, the panes leave their black background to the
    // cleared window: that halves the work for every key press.
    cx.update(|cx| {
        cx.set_global(terminal::Drawing {
            fill_background: !software,
        })
    });
    // The typefaces Mimir is drawn in: where one is not installed the
    // window says so, with the package that has it (`docs/SPEC.md`,
    // "Schriften"). GPUI draws in a substitute meanwhile.
    let installed = cx.update(|cx| cx.text_system().all_font_names());
    notices.extend(mimir_ui::fonts::notice(&installed));
    cx.spawn(async move |cx: &mut AsyncApp| {
        if quit.recv().await.is_some() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
    let watched_setup = hooks_setup.clone();
    let remembered = kept.window;
    // Whether the agent panel was out, and how wide the user made it.
    let panel = kept.panel;
    let (options, places) = cx.update(|cx| {
        // GPUI says which window system this is. Only under X11 does a
        // program say where its window goes and learn where it is.
        let places = cx.compositor_name() == X11;
        let screens: Vec<Screen> = cx
            .displays()
            .iter()
            .map(|display| {
                let bounds = display.bounds();
                Screen {
                    x: f32::from(bounds.origin.x),
                    y: f32::from(bounds.origin.y),
                    width: f32::from(bounds.size.width),
                    height: f32::from(bounds.size.height),
                }
            })
            .collect();
        // The window opens as it was left, as far as that still fits the
        // displays that are there now. What a test fixed wins: a test has
        // to know where the window is and how large.
        let opening = remembered.opening(fixed, &screens, places);
        let extent = size(px(opening.width), px(opening.height));
        let bounds = match opening.position {
            Some((x, y)) => Bounds::new(point(px(x), px(y)), extent),
            None => Bounds::centered(None, extent, cx),
        };
        let window_bounds = match opening.state {
            WindowState::Windowed => WindowBounds::Windowed(bounds),
            // The bounds are then the ones the window comes back to.
            WindowState::Maximized => WindowBounds::Maximized(bounds),
            WindowState::Fullscreen => WindowBounds::Fullscreen(bounds),
        };
        let options = WindowOptions {
            // The name the desktop entry has too: so the desktop knows which
            // program a window belongs to.
            app_id: Some(instance::current().app_id()),
            window_bounds: Some(window_bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(window_title(test_interface).into()),
                ..Default::default()
            }),
            // Whose the bar of the window is: Mimir's, with the tabs of the
            // agents in it, where the setting and the window system allow
            // (`mimir_ui::window_bar`). The window system may answer
            // otherwise; the window reads what holds.
            window_decorations: Some(wanted(
                window_bar,
                WindowSystem::named(cx.compositor_name()),
                software,
            )),
            ..Default::default()
        };
        (options, places)
    });
    // Asked here and not by the workspace: the core answers at once, while
    // the window is busy with its first frame for a while.
    // Which sessions there are on this machine, if that is known. The core
    // says "none" also when tmux did not answer: only a list with
    // something in it is taken for the whole truth. What another window
    // restricts from here on may be about a session that is not in it.
    let asked = access.as_ref().map(|access| access.gate.clicked());
    let (first, local_sessions) = match persistence {
        Persistence::None if beside => (FirstPanes::Beside, None),
        Persistence::None => (FirstPanes::Plain, None),
        Persistence::Tmux => match core.send(Request::ListSessions {}).await {
            Response::Sessions { sessions } => {
                let known = (!sessions.is_empty()).then(|| sessions.clone());
                (FirstPanes::Sessions(sessions), known)
            }
            _ => (FirstPanes::Sessions(Vec::new()), None),
        },
    };
    // The panes of this machine that the last run kept and whose sessions
    // are gone (the machine was started anew) are opened anew, in their
    // places and their directories ("Lokale Panes nach einem Neustart des
    // Rechners"). Their names and folders are kept for them.
    let (first, local_sessions) = match (first, &kept.layout) {
        (FirstPanes::Sessions(sessions), Some(layout)) => {
            let mut anew = workspace::gone_after_restart(layout, &sessions);
            // One a seal keeps isolated is isolated, whatever its entry
            // says: its new shell keeps its history in no file either.
            for gone in &mut anew {
                gone.isolated |= isolated_by_seal.isolates(&gone.session);
            }
            let known = local_sessions.map(|mut known| {
                known.extend(anew.iter().map(|gone| gone.session.clone()));
                known
            });
            let first = if anew.is_empty() {
                FirstPanes::Sessions(sessions)
            } else {
                FirstPanes::Restarted { sessions, anew }
            };
            (first, known)
        }
        (first, _) => (first, local_sessions),
    };
    // What the machine is called is the core's to say, like everything
    // about a host.
    let host = match core.send(Request::Host {}).await {
        Response::Host { name, .. } => name,
        _ => String::new(),
    };
    // The sessions on hosts that the last run left, and the profiles:
    // asked here for the same reason. The panes of the sessions come back
    // with the window, and the sidebar lists the profiles from the start.
    // Beside another Mimir they are that one's: none is taken up, and with
    // nothing known below, nothing kept about any of them is removed.
    let left = match core.send(Request::ListHostSessions {}).await {
        Response::HostSessions { sessions } if !beside => sessions,
        _ => Vec::new(),
    };
    // A name kept for a session that is gone is removed, so that a later
    // session of the same name does not inherit it. Like the list of this
    // machine, an empty list of hosts may be one that could not be read:
    // then nothing of that side is removed.
    if let Some(names) = &pane_names {
        let host_sessions: Option<Vec<SessionKey>> = (!left.is_empty()).then(|| {
            left.iter()
                .map(|kept| SessionKey::host(kept.profile.clone(), kept.session.clone()))
                .collect()
        });
        let _ = names.forget_gone(local_sessions.as_deref(), host_sessions.as_deref());
    }
    // Where the store names another level of the record for this machine
    // than the one that holds, the user hears it at the start, not only
    // on the page "Hooks" (finding SO-12 of the review of 25 December
    // 2026): Mimir may be recording what they switched off, until the
    // vault is open or the level is chosen again.
    if let Response::RecordStatus { status } = core.send(Request::RecordStatus {}).await {
        notices.extend(mimir_ui::data_notice::record_not_followed(&status));
    }
    // The same for the switches of panes: one never passes to a later
    // session.
    if let (Some(access), Some(asked)) = (&access, asked) {
        let host_sessions: Option<Vec<(String, String)>> = (!left.is_empty()).then(|| {
            left.iter()
                .map(|kept| (kept.profile.clone(), kept.session.clone()))
                .collect()
        });
        access.gate.end_gone_switches_as_of(
            asked,
            local_sessions.as_deref(),
            host_sessions.as_deref(),
        );
    }
    // The same for which folder the pane of a session was in. The folders
    // themselves stay.
    if let Some(folders) = &pane_folders {
        let host_sessions: Option<Vec<SessionKey>> = (!left.is_empty()).then(|| {
            left.iter()
                .map(|kept| SessionKey::host(kept.profile.clone(), kept.session.clone()))
                .collect()
        });
        let _ = folders.forget_gone(local_sessions.as_deref(), host_sessions.as_deref());
    }
    let profiles = match core.send(Request::ListProfiles {}).await {
        Response::Profiles { profiles, .. } => profiles,
        _ => Vec::new(),
    };
    // Only sessions can be put back: without them the arrangement the last
    // run left is not handed to the window.
    let restored = match persistence {
        Persistence::Tmux => kept.layout.clone(),
        Persistence::None => None,
    };
    // What this run keeps in the layout file. Whatever may have changed it
    // says so through `changed`; the file is written away from here.
    let (changed, mut changes) = mpsc::channel::<()>(1);
    let keeping = keep_at.map(|at| {
        Rc::new(RefCell::new(Keeping {
            at,
            arrangement: persistence == Persistence::Tmux,
            fixed,
            places,
            now: kept,
            written,
        }))
    });
    let at_the_window = keeping.clone().map(|keeping| (keeping, changed.clone()));
    // The core hears of every isolation, also of panes isolated as they
    // come back: the record of their agents is kept from clients from
    // then on, and everything before it ("Aufzeichnung der Agenten").
    let sealer = core.clone();
    // The core may answer for the first panes before anybody listens to the
    // workspace below: what it says until then is kept.
    let early: Rc<RefCell<Option<EarlyEvents>>> = Rc::default();
    let keeps_early = early.clone();
    let opened = cx
        .open_window(options, move |window, cx| {
            let client: Rc<dyn CoreClient> = Rc::new(core);
            let workspace = cx.new(|cx| {
                let mut workspace = Workspace::new(client, first, window, cx);
                if let Some(names) = pane_names {
                    workspace.keep_pane_names(names);
                }
                if let Some(folders) = pane_folders {
                    workspace.keep_pane_folders(folders);
                }
                workspace
            });
            *keeps_early.borrow_mut() = Some(EarlyEvents::of(&workspace, cx));
            workspace.update(cx, |workspace, cx| {
                // Notices on the desktop are for the user. A run that a
                // test drives keeps the silent one: no test may put a
                // notice on the desktop of the machine it runs on.
                if !test_interface {
                    workspace.set_notifier(Rc::new(SystemNotifier::new()));
                }
                workspace.set_link_opener(Rc::new(link_opener));
                workspace.set_host(&host, cx);
                // The strip of the agents at the top of the window, and
                // who draws the bar of the window. What the title of the
                // window says beyond the name of the program stands in the
                // corner of the strip at all times: the system's bar may be
                // gone, or hidden by the compositor.
                let says_more = instance::current().name().is_some() || test_interface;
                let framing = Framing {
                    title: says_more.then(|| window_title(test_interface)),
                    instance: instance::current().name().map(str::to_owned),
                    test_mode: test_interface,
                    choice: window_bar,
                    system: WindowSystem::named(cx.compositor_name()),
                    software,
                };
                workspace.frame_window(framing, window, cx);
                // The text size applies before the first frame, and the
                // settings page keeps a new choice where it came from: as
                // an entry, or in the file of before while that could not
                // be taken over.
                match kept_settings {
                    Some(entries) => workspace.keep_text_size_in_entries(entries),
                    None => {
                        workspace.keep_text_size_in(settings_info.file.clone(), settings_refused)
                    }
                }
                workspace.set_text_size(text_size, window, cx);
                workspace.set_settings_info(settings_info, cx);
                workspace.set_hooks_setup(hooks_setup, cx);
                // Before the core has answered for the first pane.
                // Before the first pane comes back, too: the panes of these
                // sessions are held to their seals from the moment they are
                // known.
                workspace.hold_sessions(held_sessions);
                workspace.set_isolated_by_seal(isolated_by_seal);
                // Before the first pane as well: each begins isolated.
                if let Some(notice) = data_unusable {
                    workspace.stand_on_unusable_data(notice, cx);
                }
                if let Some(named) = named_sessions {
                    workspace.sessions_named_by_the_list(named);
                }
                if let Some(layout) = restored {
                    workspace.restore_layout(layout, cx);
                }
                // The agent panel is as it was left, with or without
                // sessions: it is no part of the arrangement of the panes.
                workspace.restore_agent_panel(panel, window, cx);
                // With the layout in place, so that each pane finds its
                // place in it. Without sessions this hands over the
                // profiles alone.
                workspace.reopen_host_sessions(left, profiles, window, cx);
            });
            if let Some((keeping, changed)) = at_the_window {
                // The window says when its size, its state or its place
                // changes. It is not looked at here, in the middle of a
                // change, but once things are quiet.
                workspace.update(cx, |_, cx| {
                    cx.observe_window_bounds(window, move |_, _, _| {
                        let _ = changed.try_send(());
                    })
                    .detach();
                });
                // Closed by the user, the window is gone before the program
                // ends: this is the last moment to look at it. The control
                // of Mimir's own bar asks the very same before it removes
                // the window (`Workspace::close_window`), so that both
                // ways out are one.
                let weak = workspace.downgrade();
                let asked = close_ask(move |window, cx| {
                    let _ = weak.read_with(cx, |workspace, cx| {
                        keeping.borrow_mut().look(workspace, window, cx);
                    });
                    true
                });
                let for_the_strip = asked.clone();
                workspace.update(cx, |workspace, _| {
                    workspace.ask_before_the_window_closes(for_the_strip);
                });
                window.on_window_should_close(cx, move |window, cx| asked(window, cx));
            }
            // Each on its own, so that the user closes them one by one.
            if !notices.is_empty() {
                workspace.update(cx, |workspace, cx| workspace.set_start_notices(notices, cx));
            }
            if vault_is_shut {
                workspace.update(cx, |workspace, _| workspace.set_vault_shut_by_start());
            }
            if !standing.is_empty() {
                workspace.update(cx, |workspace, cx| {
                    workspace.set_standing_notices(standing, cx)
                });
            }
            window.focus(&workspace.focus_handle(cx), cx);
            workspace
        })
        .await;
    let window = match opened {
        Ok(window) => window,
        Err(error) => {
            eprintln!(
                "mimir: {}",
                t!("cli.no_window", reason = format!("{error:#}"))
            );
            no_window.store(true, std::sync::atomic::Ordering::SeqCst);
            cx.update(|cx| cx.quit());
            return;
        }
    };
    if let Some(before) = before {
        before.said();
    }

    // The page about AI and the sidebar show what is true of AI access:
    // whenever something may have changed, the state is put together anew
    // (the gate and the server are asked, away from the interface) and
    // handed to the window. The log is no part of it: its page asks for it.
    let (refresh, mut refreshes) = mpsc::channel::<()>(1);
    let program = std::env::current_exe().ok();
    let preset_setup = watched_setup.clone();
    let request_setup = watched_setup.clone();
    cx.spawn({
        let access = access.clone();
        let unavailable = ai_unavailable.clone();
        let look_again = refresh.downgrade();
        async move |cx: &mut AsyncApp| {
            while refreshes.recv().await.is_some() {
                let Ok(isolated) = cx.update(|cx| {
                    window.update(cx, |workspace, _, _| workspace.isolated_panes().len())
                }) else {
                    break;
                };
                let (access, unavailable, program) =
                    (access.clone(), unavailable.clone(), program.clone());
                let setup = preset_setup.clone();
                let state = cx
                    .background_spawn(async move {
                        let presets = access
                            .as_deref()
                            .map(|access| PresetsState::read(&access.gate, &setup));
                        let access = access.as_deref().ok_or(unavailable.as_str());
                        let state = AiState {
                            presets,
                            ..ai_state(access, isolated, test_interface, None)
                        };
                        with_commands(state, program.as_deref())
                    })
                    .await;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_millis() as u64);
                let not_kept = state.limits_not_kept;
                let shown = cx.update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        workspace.set_ai_state(state, now, cx)
                    })
                });
                if shown.is_err() {
                    break;
                }
                // Mimir goes on trying to write it, and the page says so until
                // it is done.
                if not_kept {
                    let look_again = look_again.clone();
                    cx.spawn(async move |cx: &mut AsyncApp| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(2))
                            .await;
                        if let Some(refresh) = look_again.upgrade() {
                            let _ = refresh.try_send(());
                        }
                    })
                    .detach();
                }
            }
        }
    })
    .detach();
    // The program of the checking hook, held against what was installed: at
    // once, and from then on every few seconds, away from the interface.
    if let Some(watch) = hook_watch {
        cx.spawn({
            async move |cx: &mut AsyncApp| loop {
                let (watch, setup) = (watch.clone(), watched_setup.clone());
                let look = cx.background_spawn(async move { watch.look(&setup) }).await;
                let shown = cx.update(|cx| {
                    window.update(cx, |workspace, _, cx| workspace.set_hook_program(look, cx))
                });
                if shown.is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(mimir_ui::hook_watch::EVERY)
                    .await;
            }
        })
        .detach();
    }
    // The page with the log: whenever it asks, the log is read away from
    // the interface and handed to the window.
    let (audit_refresh, mut audit_refreshes) = mpsc::channel::<()>(1);
    cx.spawn({
        let access = access.clone();
        let unavailable = ai_unavailable.clone();
        let core_log = core_log.clone();
        async move |cx: &mut AsyncApp| {
            while audit_refreshes.recv().await.is_some() {
                let (access, unavailable) = (access.clone(), unavailable.clone());
                let core_log = core_log.clone();
                let state = cx
                    .background_spawn(async move {
                        audit_state(
                            access.as_deref().ok_or(unavailable.as_str()),
                            core_log.state(),
                        )
                    })
                    .await;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_millis() as u64);
                let shown = cx.update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        workspace.set_audit_state(state, now, cx)
                    })
                });
                if shown.is_err() {
                    break;
                }
            }
        }
    })
    .detach();
    say_what_is_not_logged(core_log.watch_unwritten(), window, cx);
    say_what_came_to_nothing(&gate_work, window, cx);
    if let Some(access) = &access {
        log_what_is_owed(&gate_work, &access.gate, cx);
    }
    // Clients come and go without the user doing anything in the window.
    if let Some(mut clients) = access.as_ref().and_then(|access| access.watch_clients()) {
        let refresh = refresh.clone();
        cx.spawn(async move |_: &mut AsyncApp| {
            while clients.changed().await.is_ok() {
                let _ = refresh.try_send(());
            }
        })
        .detach();
    }
    let _ = refresh.try_send(());

    cx.update(|cx| {
        if let Ok(workspace) = window.entity(cx) {
            // The gate waits on the agents (`wait_for`): it hears them
            // whenever they change.
            if let Some(access) = &access {
                let gate = access.gate.clone();
                workspace.update(cx, |workspace, _| {
                    workspace.tell_agents_to(move |agents, remote| gate.set_agents(agents, remote));
                });
            }
            let access = access.clone();
            let refresh = refresh.clone();
            let audit_refresh = audit_refresh.clone();
            let sealer = sealer.clone();
            let gate_work = gate_work.clone();
            // Once a change is written the page shows it.
            let shows_it = {
                let refresh = refresh.clone();
                move || {
                    let refresh = refresh.clone();
                    move || {
                        let _ = refresh.try_send(());
                    }
                }
            };
            // What the user said about the isolation of each pane, so that
            // an answer of the core counts only for the latest word.
            let isolation_turns = Rc::new(RefCell::new(isolation_marks::Turns::default()));
            cx.subscribe(&workspace, move |emitter, event: &WorkspaceEvent, cx| {
                match event {
                    WorkspaceEvent::Empty => cx.quit(),
                    WorkspaceEvent::LiftWanted { pane, number } => {
                        let gate = access.as_ref().map(|access| &access.gate);
                        lift(&gate_work, gate, &sealer, &emitter, (*pane, *number), cx);
                    }
                    // The gate knows of an isolation before the next call.
                    // That one was lifted it hears once the core has
                    // written the mark that closes what the pane showed
                    // and what its agents did until then
                    // (`mimir_ui::isolation_marks`).
                    WorkspaceEvent::Isolated { pane, isolated } => {
                        let (pane, isolated) = (*pane, *isolated);
                        let gate_change = UserChange::Isolated {
                            pane: pane.0,
                            isolated,
                        };
                        if let (Some(access), true) = (&access, isolated) {
                            // An isolation the window made itself, before
                            // it knew whose pane it is, is let go without
                            // the user's yes; the user's own is not.
                            let kept = emitter.read(cx).is_isolation_kept(pane, true);
                            access.gate.isolation_is_the_windows_own(pane.0, !kept);
                            gate_work.change(&access.gate, gate_change.clone(), shows_it());
                        }
                        let turn = isolation_turns.borrow_mut().next(pane);
                        // How the isolation came, as the window knows it
                        // now: one that only stands until a pane is placed
                        // is none the core writes down.
                        let how = emitter.read(cx).isolation_began(pane);
                        // `send` queues the request at once.
                        let written = sealer.send(Request::SealRecord {
                            pane,
                            isolated,
                            how,
                        });
                        // After the core was told: whoever looks at a
                        // client again because of this count finds the
                        // pane isolated there (`mimir_core::peer_lineage`).
                        if let (Some(access), true) = (&access, isolated) {
                            access.isolation_seen.isolated();
                        }
                        // Kept with the session on its host, also by a run
                        // that keeps no list of sessions.
                        if emitter.read(cx).is_isolation_kept(pane, isolated) {
                            drop(sealer.send(Request::KeepIsolation { pane, isolated }));
                        }
                        let turns = isolation_turns.clone();
                        let (access, work, after) = (access.clone(), gate_work.clone(), shows_it());
                        let window = emitter.downgrade();
                        cx.spawn(async move |cx: &mut AsyncApp| {
                            let response = written.await;
                            let latest = turns.borrow().is_latest(pane, turn);
                            match isolation_marks::outcome(isolated, latest, &response) {
                                Outcome::Open => {
                                    if let Some(access) = &access {
                                        work.change(&access.gate, gate_change, after);
                                    }
                                }
                                Outcome::Overtaken => {}
                                // The pane stays isolated at the gate; the
                                // window isolates it again and says why.
                                Outcome::NotLifted { code, message } => {
                                    let _ = window.update(cx, |workspace, cx| {
                                        workspace.isolation_not_lifted(pane, code, &message, cx);
                                    });
                                }
                                Outcome::NotWritten { code, message } => {
                                    let _ = window.update(cx, |workspace, cx| {
                                        workspace.isolation_not_written(pane, code, &message, cx);
                                    });
                                }
                            }
                        })
                        .detach();
                    }
                    // The user confirmed in the window that an isolation
                    // is lifted or simple commands run unasked: the log
                    // says so and how the yes came, before what follows
                    // from it.
                    WorkspaceEvent::Confirmed { ticket, way, .. } => {
                        if let Some(access) = &access {
                            let ticket = mimir_core::access::Ticket(*ticket);
                            gate_work.confirm(&access.gate, ticket, *way);
                        }
                    }
                    // The window asks the user whether to give an AI more:
                    // the gate holds the ticket from now, by its own clock.
                    WorkspaceEvent::WideningAsked { ticket, what } => {
                        if let Some(access) = &access {
                            let ticket = mimir_core::access::Ticket(*ticket);
                            access.gate.ask_to_widen(ticket, what.clone());
                        }
                    }
                    // One ticket for a list: every level the user wants on
                    // at once. One yes, an entry for each, all or none.
                    WorkspaceEvent::WideningsAsked { ticket, what } => {
                        if let Some(access) = &access {
                            let ticket = mimir_core::access::Ticket(*ticket);
                            access.gate.ask_to_widen_all(ticket, what.clone());
                        }
                    }
                    WorkspaceEvent::WideningDropped { ticket } => {
                        if let Some(access) = &access {
                            access
                                .gate
                                .withdraw_widening(mimir_core::access::Ticket(*ticket));
                        }
                    }
                    // Settings presets: what gets stricter holds at once, the
                    // rest once the gate has logged and kept it.
                    WorkspaceEvent::Preset(request) => {
                        if let Some(access) = &access {
                            let owners = Owners {
                                work: &gate_work,
                                gate: &access.gate,
                                core: &sealer,
                                setup: &request_setup,
                            };
                            change_presets(owners, request, &emitter, shows_it(), cx);
                            access.disconnect_if_off();
                        }
                    }
                    WorkspaceEvent::PresetAsked { ticket, what } => {
                        if let Some(access) = &access {
                            let ticket = mimir_core::access::Ticket(*ticket);
                            access.gate.ask_to_widen_all(ticket, what.clone());
                        }
                    }
                    WorkspaceEvent::PresetConfirmed { ticket, way } => {
                        if let Some(access) = &access {
                            let yes = (*ticket, *way);
                            open_preset(&gate_work, &access.gate, yes, &emitter, shows_it(), cx);
                        }
                    }
                    // The user has simple AI commands of a pane asked about
                    // again: the gate logs it; the refresh below shows it.
                    // Nothing in the window switches them on.
                    WorkspaceEvent::SimpleCommandsOff { pane, site } => {
                        if let Some(access) = &access {
                            let change = UserChange::SimpleCommands {
                                pane: pane.0,
                                site: *site,
                                on: false,
                            };
                            gate_work.change(&access.gate, change, shows_it());
                        }
                    }
                    // The user's one switch, "AI may work": on only with
                    // the ticket the user confirmed, off at once, with
                    // access if the switch had given it.
                    WorkspaceEvent::OpenMode { on } => {
                        if let Some(access) = &access {
                            let change = UserChange::Open { on: *on };
                            gate_work.change(&access.gate, change, shows_it());
                            if !on {
                                access.disconnect_if_off();
                            }
                        }
                    }
                    // A pane that is there and not isolated while that
                    // switch is on: the gate decides whether it becomes an
                    // open one, and logs it first. The state is shown anew
                    // only where something came of it.
                    WorkspaceEvent::OpenTakes { pane, site } => {
                        if let Some(access) = &access {
                            let gate = Arc::clone(&access.gate);
                            let (pane, site, after) = (pane.0, *site, shows_it());
                            gate_work.push(move || {
                                if gate.open_takes(pane, site) {
                                    after();
                                }
                            });
                        }
                    }
                    // A pane an AI client opened beside one in auto mode:
                    // the gate looks up itself whether it takes it over.
                    WorkspaceEvent::AutoInherit { pane } => {
                        if let Some(access) = &access {
                            let gate = Arc::clone(&access.gate);
                            let (pane, after) = (pane.0, shows_it());
                            gate_work.push(move || {
                                gate.inherit_auto_mode(pane);
                                after();
                            });
                        }
                    }
                    // Off in each pane it is on in, at once, and a yes that
                    // still waits is void: one change, whatever the window
                    // last heard.
                    WorkspaceEvent::AutoModeAllOff => {
                        if let Some(access) = &access {
                            let change = UserChange::AutoModeAllOff;
                            gate_work.change(&access.gate, change, shows_it());
                            access.disconnect_if_off();
                        }
                    }
                    // The bar lists of the checking hook. A rule that is
                    // put in holds at once; the rest once the gate has
                    // logged and kept it.
                    WorkspaceEvent::Bars(change) => {
                        if let Some(access) = &access {
                            let after = shows_it();
                            let (tell, told) = oneshot::channel();
                            change_bars(&gate_work, &access.gate, change.clone(), move |made| {
                                let _ = tell.send(made);
                                after();
                            });
                            let workspace = emitter.downgrade();
                            cx.spawn(async move |cx: &mut AsyncApp| {
                                if let Ok(false) = told.await {
                                    let _ = workspace.update(cx, |workspace, cx| {
                                        let said = t!("notice.bar_failed").into_owned();
                                        workspace.show_notice(said, cx);
                                    });
                                }
                            })
                            .detach();
                        }
                    }
                    // The log is read from the disk for its page.
                    WorkspaceEvent::AuditRequested => {
                        let _ = audit_refresh.try_send(());
                        return;
                    }
                    // What the user switches on the page about AI. The gate
                    // is told first; a client that is connected when access
                    // goes off is disconnected at once.
                    WorkspaceEvent::Ai(event) => {
                        if let Some(access) = &access {
                            let settings = access.gate.settings();
                            match event {
                                // Switching on gives an AI more: the gate
                                // takes it only with the ticket the user
                                // confirmed (`GateWork::switch`). Switching
                                // off holds at once.
                                AiPageEvent::AccessToggled(enabled) => {
                                    let enabled = *enabled;
                                    gate_work.switch(
                                        &access.gate,
                                        enabled && !settings.enabled,
                                        move |now| AccessSettings { enabled, ..now },
                                        shows_it(),
                                    );
                                    if !enabled {
                                        access.disconnect_all();
                                    }
                                }
                                // After the one yes to all of them: all or
                                // none.
                                AiPageEvent::LevelsOn(levels) => {
                                    gate_work.levels_on(&access.gate, levels, shows_it());
                                }
                                // Off holds for the machine, whatever the
                                // page showed: also after a restart, and in
                                // every other window.
                                AiPageEvent::LevelsOff => {
                                    gate_work.levels_off(&access.gate, shows_it());
                                    // It ends the one switch, and with it
                                    // access where that had given it.
                                    access.disconnect_if_off();
                                }
                                AiPageEvent::DisconnectRequested => access.disconnect_all(),
                                // A rule the user removed holds no longer
                                // from the next call on.
                                AiPageEvent::RuleRemoved(id) => {
                                    let change = UserChange::RuleRemoved(id.clone());
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                // What the user allowed for one pane, taken
                                // away there: the next call asks again.
                                AiPageEvent::PanePermissionsTaken(pane) => {
                                    access.gate.drop_pane_permissions(*pane);
                                }
                                // The highest level of one pane: the gate
                                // decides, keeps and logs it, and the page
                                // shows what holds afterwards.
                                AiPageEvent::PaneLevelChosen(pane, highest) => {
                                    let change = UserChange::PaneLevel {
                                        pane: *pane,
                                        highest: *highest,
                                    };
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                // Sets of approvals: what takes a right
                                // away holds at once, the rest once the
                                // gate has kept and logged it.
                                AiPageEvent::PaneSetToggled { pane, set, on } => {
                                    let change = UserChange::PaneSet {
                                        pane: *pane,
                                        set: set.clone(),
                                        on: *on,
                                    };
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                AiPageEvent::SetRemoved(id) => {
                                    let change = UserChange::SetRemoved(id.clone());
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                AiPageEvent::SetRuleRemoved { set, rule } => {
                                    let change = UserChange::SetRuleRemoved {
                                        set: set.clone(),
                                        rule: rule.clone(),
                                    };
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                // The clients the user made. One that is
                                // removed is gone when this returns, with
                                // its connections; what gives waits on the
                                // thread for its ticket.
                                AiPageEvent::ClientRemoved(id) => {
                                    let change = UserChange::ClientRemoved(id.clone());
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                AiPageEvent::ClientLevelChosen(id, highest) => {
                                    let change = UserChange::ClientLevel {
                                        client: id.clone(),
                                        highest: *highest,
                                    };
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                AiPageEvent::ClientUnpinned(id) => {
                                    let change = UserChange::ClientUnpinned(id.clone());
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                // Reads the whole program for its digest:
                                // on the thread, and the window says where
                                // nothing came of it.
                                AiPageEvent::ClientPinned(id, shown) => {
                                    let (id, shown) = (id.clone(), shown.clone());
                                    let after = shows_it();
                                    let (tell, told) = oneshot::channel();
                                    gate_work.give(&access.gate, move |gate, clicked| {
                                        let _ = tell.send(gate.pin_client(clicked, &id, &shown));
                                        after();
                                    });
                                    let workspace = emitter.downgrade();
                                    cx.spawn(async move |cx: &mut AsyncApp| {
                                        if let Ok(false) = told.await {
                                            let _ = workspace.update(cx, |workspace, cx| {
                                                let said = t!("notice.client_not_pinned");
                                                workspace.show_notice(said.into_owned(), cx);
                                            });
                                        }
                                    })
                                    .detach();
                                }
                                AiPageEvent::ClientsChecked => {
                                    let after = shows_it();
                                    gate_work.give_or_tell(&access.gate, move |gate, clicked| {
                                        let done = gate.clients_are_checked(clicked);
                                        after();
                                        done
                                    });
                                }
                                // The gate writes its key file. The key comes
                                // back once, for a user who asks the page for
                                // it, and is in no log and no state.
                                AiPageEvent::ClientAdded(name, highest) => {
                                    let (name, highest) = (name.clone(), *highest);
                                    let after = shows_it();
                                    let (tell, told) = oneshot::channel();
                                    gate_work.give(&access.gate, move |gate, clicked| {
                                        let _ =
                                            tell.send(gate.make_client(clicked, &name, highest));
                                        after();
                                    });
                                    let workspace = emitter.downgrade();
                                    cx.spawn(async move |cx: &mut AsyncApp| {
                                        let Ok(made) = told.await else {
                                            return;
                                        };
                                        let _ = workspace.update(cx, |workspace, cx| {
                                            workspace.show_made_client(made, cx);
                                        });
                                    })
                                    .detach();
                                }
                                AiPageEvent::SetAdded(_)
                                | AiPageEvent::SetConfirmed(..)
                                | AiPageEvent::SetImportRequested(_)
                                | AiPageEvent::SetExportRequested(..) => {
                                    let event = event.clone();
                                    let after = shows_it();
                                    let (tell, told) = oneshot::channel();
                                    gate_work.give(&access.gate, move |gate, clicked| {
                                        let _ = tell.send(change_sets(gate, clicked, &event));
                                        after();
                                    });
                                    let workspace = emitter.downgrade();
                                    cx.spawn(async move |cx: &mut AsyncApp| {
                                        if let Ok(Some(said)) = told.await {
                                            let _ = workspace.update(cx, |workspace, cx| {
                                                workspace.show_notice(said, cx);
                                            });
                                        }
                                    })
                                    .detach();
                                }
                                // Kept and logged by the gate; it holds
                                // from the next check on.
                                AiPageEvent::DeveloperChanged(switch, on) => {
                                    let change = UserChange::DeveloperSwitch(*switch, *on);
                                    gate_work.change(&access.gate, change, shows_it());
                                }
                                // The user's word on the page about an
                                // entry without its seal: the gate seals
                                // it or takes it away, and logs it.
                                // Only what the page showed: if the entry
                                // says something else by now, nothing is
                                // sealed, and the page shows it anew.
                                AiPageEvent::SealConfirmed(entry) => {
                                    let entry = entry.clone();
                                    let after = shows_it();
                                    gate_work.give_or_tell(&access.gate, move |gate, clicked| {
                                        let done = gate.confirm(clicked, &entry);
                                        after();
                                        done
                                    });
                                }
                                // "Seal these", for what counted before a
                                // vault was set up: only what the page
                                // showed, each sealed and logged by the
                                // gate if it still says exactly that.
                                AiPageEvent::NotedSealed(shown) => {
                                    let shown = shown.clone();
                                    let after = shows_it();
                                    gate_work.give_or_tell(&access.gate, move |gate, clicked| {
                                        let sealed = gate.confirm_noted(clicked, &shown);
                                        after();
                                        sealed == shown.len()
                                    });
                                }
                                // What is kept for a session no pane
                                // shows: only what the page listed.
                                AiPageEvent::LimitLifted(limit) => {
                                    let limit = limit.clone();
                                    let after = shows_it();
                                    gate_work.give_or_tell(&access.gate, move |gate, clicked| {
                                        let done = gate.lift_kept_limit(clicked, &limit);
                                        after();
                                        done
                                    });
                                }
                                // A remembered session taken away is not
                                // deleted but isolated: the gate marks its
                                // entry, and the window isolates its pane
                                // as the user's own isolation.
                                AiPageEvent::SealDiscarded(shown) => {
                                    let entry = shown.clone();
                                    let after = shows_it();
                                    let (tell, told) = oneshot::channel();
                                    gate_work.take_away(
                                        &access.gate,
                                        shown,
                                        move |gate, clicked| {
                                            let kind = entry.kind;
                                            let panes = gate.panes_of_entry(&entry.id);
                                            // A session kept isolated is named
                                            // by what the page listed: its
                                            // panes are found by the name of
                                            // the session.
                                            let session = (kind == SealedKind::SessionRemoved)
                                                .then(|| entry.what.clone());
                                            if gate.discard(clicked, &entry) {
                                                let panes = if kind == SealedKind::Session {
                                                    panes
                                                } else {
                                                    Vec::new()
                                                };
                                                let _ = tell.send(Ok((panes, session)));
                                            } else if let Some((file, reason)) =
                                                gate.unread_stays(&entry)
                                            {
                                                let _ = tell.send(Err(
                                                    mimir_ui::ai_page::file_stays_text(
                                                        &file, &reason,
                                                    ),
                                                ));
                                            }
                                            after();
                                        },
                                    );
                                    let workspace = emitter.downgrade();
                                    cx.spawn(async move |cx: &mut AsyncApp| {
                                        let Ok(told) = told.await else {
                                            return;
                                        };
                                        let _ = workspace.update(cx, |workspace, cx| {
                                            let (panes, session) = match told {
                                                Ok(done) => done,
                                                Err(said) => {
                                                    workspace.show_notice(said, cx);
                                                    return;
                                                }
                                            };
                                            for pane in panes {
                                                workspace.isolate_pane(PaneId(pane), cx);
                                            }
                                            if let Some(session) = session {
                                                workspace.isolate_session(&session, cx);
                                            }
                                        });
                                    })
                                    .detach();
                                }
                                // The page was opened and may show what
                                // is old: it is told what is true below.
                                // The others are the window's own.
                                AiPageEvent::StateRequested
                                | AiPageEvent::PaneIsolationToggled(_)
                                | AiPageEvent::PaneSimpleToggled(_)
                                | AiPageEvent::AutoModeAllOff
                                | AiPageEvent::OpenToggled
                                | AiPageEvent::LogRequested
                                | AiPageEvent::HooksRequested
                                | AiPageEvent::VaultRequested
                                | AiPageEvent::VaultGoneConfirmed
                                | AiPageEvent::SealsAnewRequested
                                | AiPageEvent::Closed
                                | AiPageEvent::ClientCommandCopied(_)
                                | AiPageEvent::CommandCopied => {}
                            }
                        }
                    }
                    // The gate holds a pane brought back from a remembered
                    // session to the seal of its entry, and knows the
                    // profile of a pane on a host, before anybody asks.
                    WorkspaceEvent::Held { pane, entry } => {
                        if let Some(access) = &access {
                            access.gate.hold_pane(pane.0, entry.clone());
                        }
                    }
                    WorkspaceEvent::PaneProfile { pane, profile } => {
                        if let Some(access) = &access {
                            access.gate.set_pane_profile(pane.0, profile.clone());
                        }
                    }
                    // The highest level of a pane is kept for its session
                    // by name: known before anybody asks.
                    WorkspaceEvent::SessionNamed {
                        pane,
                        profile,
                        session,
                        new,
                    } => {
                        if let Some(access) = &access {
                            let change = UserChange::PanePlace {
                                pane: pane.0,
                                profile: profile.clone(),
                                session: session.clone(),
                                new: *new,
                            };
                            gate_work.change(&access.gate, change, || {});
                        }
                    }
                    // The switch of a pane is kept for its very session:
                    // the host says when that was made, and the page and
                    // the marks follow once the gate knows it.
                    WorkspaceEvent::SessionShown {
                        pane,
                        profile,
                        session,
                    } => {
                        if let Some(access) = &access {
                            let made = sealer.send(Request::SessionMade { pane: *pane });
                            let (gate, work) = (access.gate.clone(), gate_work.clone());
                            let after = shows_it();
                            let (pane, profile, shown) = (pane.0, profile.clone(), session.clone());
                            cx.spawn(async move |_: &mut AsyncApp| {
                                if let Response::SessionMade {
                                    session: Some(session),
                                    created: Some(created),
                                } = made.await
                                {
                                    if session == shown {
                                        let session = PaneSession {
                                            profile,
                                            session,
                                            created,
                                        };
                                        work.push(move || {
                                            gate.set_pane_session(pane, session);
                                            after();
                                        });
                                    }
                                }
                            })
                            .detach();
                        }
                        return;
                    }
                    WorkspaceEvent::SessionLeft {
                        pane,
                        profile,
                        session,
                    } => {
                        if let Some(access) = &access {
                            let gate = access.gate.clone();
                            let (pane, profile, session) =
                                (pane.0, profile.clone(), session.clone());
                            gate_work.push(move || {
                                gate.end_switch(pane, profile.as_deref(), &session);
                            });
                        }
                    }
                    // The vault opened or locked: what the seals let
                    // through is read anew below, and the marks of the
                    // panes follow at once. The seals of what the user
                    // took away while it was locked go now.
                    // And auto mode of the panes ends with a vault that is
                    // locked, in every window: it does not come back.
                    WorkspaceEvent::VaultChanged => {
                        if let Some(access) = &access {
                            if access.gate.rights_wait_for_vault() {
                                access.gate.vault_was_locked();
                                access.disconnect_if_off();
                            }
                            let gate = Arc::clone(&access.gate);
                            // With what the end of the switch owes the
                            // register: at once, not with the next minute
                            // (finding L5 of the review of
                            // `d5067bfd..52146341`).
                            gate_work.push(move || gate.log_machine_takings());
                        }
                        if let (false, Some(access)) = (beside, &access) {
                            gate_work.settle(&access.gate, shows_it());
                        }
                    }
                }
                // Whatever it was, the page shows what is true afterwards.
                let _ = refresh.try_send(());
            })
            .detach();
            // What was said of the first panes meanwhile, before anybody
            // else can say more.
            if let Some(early) = early.take() {
                early.tell_again(&workspace, cx);
            }
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });

    // The arrangement of the panes and the place of the window are kept for
    // the next run.
    if let Some(keeping) = keeping {
        cx.update(|cx| {
            // Without sessions no arrangement is kept. The workspace has
            // something to say all the same: how the agent panel was left.
            if let Ok(workspace) = window.entity(cx) {
                let changed = changed.clone();
                cx.observe(&workspace, move |_, _| {
                    let _ = changed.try_send(());
                })
                .detach();
            }
            // Quitting right after a change must not lose it.
            let at_the_end = keeping.clone();
            cx.on_app_quit(move |cx| {
                let keeping = &at_the_end;
                // The window is still there unless the user closed it; then
                // what was seen as it closed stands.
                let looked = window.update(cx, |workspace, window, cx| {
                    keeping.borrow_mut().look(workspace, window, cx)
                });
                let last = looked.unwrap_or_else(|_| keeping.borrow().now.clone());
                // What the file holds already is not written again.
                let saved = keeping.borrow().written.as_ref() == Some(&last);
                let at = keeping.borrow().at.clone();
                async move {
                    if !saved {
                        let _ = at.save(&last);
                    }
                }
            })
            .detach();
        });
        // The first look does not wait for a change: a window that is never
        // touched has a size to remember too.
        let _ = changed.try_send(());
        let sessions_written = refresh.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            while changes.recv().await.is_some() {
                // Dragging an edge of a pane or of the window changes things
                // many times a second; the file is written when things are
                // quiet. By then the window system has also said everything
                // about a change of state, which comes in several steps.
                cx.background_executor().timer(LAYOUT_QUIET).await;
                while changes.try_recv().is_ok() {}
                let looked = cx.update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        keeping.borrow_mut().look(workspace, window, cx)
                    })
                });
                let Ok(now) = looked else {
                    break;
                };
                let unchanged = keeping.borrow().written.as_ref() == Some(&now);
                if unchanged {
                    continue;
                }
                let (at, kept) = (keeping.borrow().at.clone(), now.clone());
                let saved = cx.background_spawn(async move { at.save(&kept) }).await;
                match saved {
                    Ok(()) => {
                        keeping.borrow_mut().written = Some(now);
                        // The gate holds a pane brought back to the entry
                        // of its session, and that was written just now:
                        // what it says of the pane is asked for again.
                        let _ = sessions_written.try_send(());
                    }
                    Err(error) => eprintln!(
                        "mimir: {}",
                        t!("cli.layout_not_saved", reason = error.to_string())
                    ),
                }
            }
        })
        .detach();
    }

    // Questions of the test interface: only a program built with test mode
    // has any, and only in a run a test drives.
    #[cfg(feature = "test-mode")]
    {
        if let Some(questions) = questions {
            mimir_ui::test_mode::answer_questions(cx, window, questions);
        }
    }

    // What the gate of AI access asks of the window.
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(ask) = asks.recv().await {
            let handed = cx.update(|cx| {
                window.update(cx, |workspace, window, cx| {
                    workspace.handle_ask(ask, window, cx)
                })
            });
            // A window that is gone answers nothing: whoever asked hears
            // that, and it is never a yes.
            if handed.is_err() {
                break;
            }
        }
    })
    .detach();

    let gate = access.as_ref().map(|access| access.gate.clone());
    // Once the core has failed, the panes that end after it stay in the
    // window, so nothing about them is forgotten: which of them are
    // isolated, first of all.
    let mut core_failed = false;
    let mut batch = Vec::with_capacity(EVENT_BATCH);
    while events.recv_many(&mut batch, EVENT_BATCH).await > 0 {
        // Nothing is kept about a pane that is gone.
        for event in &batch {
            match event {
                Event::CoreFailed {} => {
                    core_failed = true;
                    if let Some(access) = &access {
                        end_access(access);
                    }
                    let _ = refresh.try_send(());
                }
                Event::PaneClosed { pane } if !core_failed => {
                    if let Some(gate) = &gate {
                        gate_work.change(gate, UserChange::PaneForgotten(pane.0), || {});
                    }
                }
                _ => {}
            }
        }
        let delivered = cx.update(|cx| {
            window.update(cx, |workspace, window, cx| {
                for event in batch.drain(..) {
                    workspace.handle_event(event, window, cx);
                }
            })
        });
        if delivered.is_err() {
            return;
        }
    }
    // The core ended while the window is there, and that word did not come
    // (a window that was busy for longer than the core waits with it): the
    // same holds.
    if !core_failed {
        if let Some(access) = &access {
            end_access(access);
        }
        let _ = refresh.try_send(());
        cx.update(|cx| {
            let _ = window.update(cx, |workspace, window, cx| {
                workspace.handle_event(Event::CoreFailed {}, window, cx);
            });
        });
    }
}

/// The file of this program, with the numbers of its owner and of the user
/// who runs it where both can be read, for the settings page.
fn this_program() -> Option<(PathBuf, Option<(u32, u32)>)> {
    let program = std::env::current_exe().ok()?;
    let owner = std::fs::metadata(&program).ok().map(|file| file.uid());
    let user = std::fs::metadata("/proc/self").ok().map(|own| own.uid());
    Some((program, owner.zip(user)))
}

/// The arguments this run was started with, after the name of the program,
/// for the settings page.
fn arguments_given() -> Vec<String> {
    std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

/// The title of the window: the one of its instance, and in a run a test
/// drives the word for that beside it (`docs/SPEC.md`, "Testmodus": test
/// mode shows itself where the instance does, not on one page alone).
fn window_title(test_interface: bool) -> String {
    let title = instance::current().window_title();
    if test_interface {
        t!("window.test_mode", title = title).into_owned()
    } else {
        title
    }
}

/// The core has failed: nothing answers an AI client any more. Access goes
/// off, and whoever is connected is disconnected.
fn end_access(access: &Access) {
    access.gate.set_settings(AccessSettings {
        enabled: false,
        ..access.gate.settings()
    });
    access.disconnect_all();
}
