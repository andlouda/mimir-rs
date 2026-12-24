//! What is checked before a window run takes anything (`docs/SPEC.md`,
//! "Start ohne Anzeige"; finding P2 of the audit of 25 December 2026).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use mimir_ui::start_checks::{changes_for, screen, Screen};

fn looked_up(
    variables: &'static [(&'static str, &'static str)],
) -> impl Fn(&str) -> Option<String> + Copy {
    move |name| {
        variables
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, value)| (*value).to_owned())
    }
}

const THERE: &str = "/run/user/1000/wayland-0";
const RUNTIME: (&str, &str) = ("XDG_RUNTIME_DIR", "/run/user/1000");

fn there(path: &Path) -> bool {
    path == Path::new(THERE)
}

/// Fails if `screen` in `src/start_checks.rs` takes an empty or missing
/// variable for a display: GPUI would then start without a window.
#[test]
fn without_a_display_in_the_environment_there_is_no_screen() {
    assert_eq!(screen(looked_up(&[]), there), Screen::None);
    assert_eq!(
        screen(looked_up(&[("WAYLAND_DISPLAY", ""), ("DISPLAY", "")]), there),
        Screen::None
    );
    // What GPUI takes for "headless" is no display either.
    assert_eq!(
        screen(looked_up(&[("GPUI_HEADLESS", "1")]), there),
        Screen::None
    );
    assert!(!Screen::None.is_there());
}

#[test]
fn the_screen_is_the_one_gpui_would_take() {
    assert_eq!(
        screen(looked_up(&[("WAYLAND_DISPLAY", "wayland-0"), RUNTIME]), there),
        Screen::Wayland
    );
    assert_eq!(
        screen(looked_up(&[("WAYLAND_DISPLAY", THERE)]), there),
        Screen::Wayland
    );
    assert_eq!(screen(looked_up(&[("DISPLAY", ":0")]), there), Screen::X11);
    // Wayland first, as GPUI reads it.
    assert_eq!(
        screen(
            looked_up(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0"), RUNTIME]),
            there
        ),
        Screen::Wayland
    );
}

/// A Wayland display whose socket is gone made GPUI end with a panic.
///
/// Fails if `screen` stops looking whether the socket is there.
#[test]
fn a_wayland_display_that_is_gone_falls_back_to_x11_or_is_refused() {
    let gone = PathBuf::from("/run/user/1000/wayland-9");
    let with_x11 = looked_up(&[("WAYLAND_DISPLAY", "wayland-9"), ("DISPLAY", ":0"), RUNTIME]);
    let found = screen(with_x11, there);
    assert_eq!(found, Screen::X11Instead(gone.clone()));
    assert!(found.is_there());
    // The window loses the variable, the programs in the panes keep it.
    let (own, for_programs) = changes_for(&found, with_x11);
    assert_eq!(own, [("WAYLAND_DISPLAY".to_owned(), None::<String>)]);
    assert_eq!(
        for_programs,
        [("WAYLAND_DISPLAY".to_owned(), Some("wayland-9".to_owned()))]
    );

    let alone = looked_up(&[("WAYLAND_DISPLAY", "wayland-9"), RUNTIME]);
    let found = screen(alone, there);
    assert_eq!(found, Screen::WaylandGone(gone));
    assert!(!found.is_there());
    // A name without a runtime directory cannot be found at all.
    assert_eq!(
        screen(looked_up(&[("WAYLAND_DISPLAY", "wayland-0")]), there),
        Screen::WaylandGone(PathBuf::from("wayland-0"))
    );
    // Nothing changes for a screen that is there.
    let (own, for_programs) = changes_for(&Screen::Wayland, alone);
    assert!(own.is_empty() && for_programs.is_empty());
}

/// Fails if `started_with::plan` leaves `GPUI_HEADLESS` in Mimir's own
/// environment: GPUI would then start without a window whatever display
/// is named.
#[test]
fn what_gpui_takes_for_headless_is_taken_from_the_window_and_left_to_the_panes() {
    let plan = mimir_ui::started_with::plan(looked_up(&[("GPUI_HEADLESS", "1")]));
    assert!(plan
        .own
        .contains(&("GPUI_HEADLESS".to_owned(), None::<String>)));
    assert!(plan
        .for_programs
        .contains(&("GPUI_HEADLESS".to_owned(), Some("1".to_owned()))));
}

/// Waits for a program started by a test, at most this long: a program
/// that does not end is the failure this guards against, and must not hang
/// the test run.
fn ended_within(child: &mut std::process::Child, patience: Duration) -> Option<i32> {
    let until = Instant::now() + patience;
    loop {
        if let Some(status) = child.try_wait().expect("the program can be asked") {
            return Some(status.code().unwrap_or(-1));
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The program itself, started with no display at all: it ends at once
/// with a failing exit code and a sentence in the user's language, and has
/// taken nothing: no lock, no socket, no file.
///
/// Fails without the check of `start_checks::screen` at the start of
/// `main` (`src/main.rs`): the program then starts without a window and
/// never ends (the test stops it after its patience and fails).
#[test]
fn the_program_started_without_a_display_ends_at_once_and_takes_nothing() {
    for (language, locale) in [("de_DE.UTF-8", "de"), ("en_US.UTF-8", "en")] {
        let place = tempfile::tempdir().unwrap();
        let home = place.path().join("home");
        let runtime = place.path().join("run");
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(&runtime).unwrap();
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_mimir"))
            .env_clear()
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", language)
            // What GPUI would take as leave to run without a window.
            .env("GPUI_HEADLESS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the program starts");
        let code = ended_within(&mut child, Duration::from_secs(30));
        assert_eq!(code, Some(1), "{locale}: ends with a failing exit code");
        let mut said = String::new();
        {
            use std::io::Read as _;
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut said)
                .unwrap();
        }
        let wanted = mimir_ui::text("cli.no_display", locale);
        assert_eq!(said.trim_end(), format!("mimir: {wanted}"), "{locale}");
        // Nothing was taken or left: both directories are as they were.
        for directory in [&home, &RUNTIME] {
            let left: Vec<_> = std::fs::read_dir(directory).unwrap().collect();
            assert!(left.is_empty(), "{locale}: {left:?}");
        }
    }
}
