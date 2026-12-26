//! What is checked before a window run takes anything (`docs/SPEC.md`,
//! "Start ohne Anzeige"; finding P2 of the audit of 25 December 2026).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use mimir_ui::start_checks::{
    answers, changes_for, changes_for_runtime, checked_fallback, fallback_notice, fallback_path,
    local_x11, look, made_fallback, no_runtime_at_all, runtime, runtime_directory, screen, Door,
    Looked, NoFallback, NoRuntime, Runtime, Screen,
};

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

/// The displays that answer in these tests: one Wayland compositor and
/// the X server `:0`.
fn there(door: &Door) -> bool {
    match door {
        Door::Wayland(socket) => socket == Path::new(THERE),
        Door::X11(number) => *number == 0,
    }
}

/// Fails if `screen` in `src/start_checks.rs` takes an empty or missing
/// variable for a display: GPUI would then start without a window.
#[test]
fn without_a_display_in_the_environment_there_is_no_screen() {
    assert_eq!(screen(looked_up(&[]), there), Screen::None);
    assert_eq!(
        screen(
            looked_up(&[("WAYLAND_DISPLAY", ""), ("DISPLAY", "")]),
            there
        ),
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
        screen(
            looked_up(&[("WAYLAND_DISPLAY", "wayland-0"), RUNTIME]),
            there
        ),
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

/// Finding NT-M3 of the review: a display that is named but does not
/// answer (a `DISPLAY` left over in a shell inside tmux, the socket file
/// of a compositor that crashed) passed the check, and GPUI then ended
/// with a panic after the run lock, the sockets and the sessions were
/// taken.
///
/// Fails if `screen` decides from the variables alone again.
#[test]
fn a_display_that_is_named_but_does_not_answer_is_no_screen() {
    // An X server that is gone.
    assert_eq!(
        screen(looked_up(&[("DISPLAY", ":7")]), there),
        Screen::X11Gone(":7".to_owned())
    );
    assert!(!Screen::X11Gone(":7".to_owned()).is_there());
    // A compositor that is gone and an X server that is gone.
    assert_eq!(
        screen(
            looked_up(&[("WAYLAND_DISPLAY", "wayland-9"), ("DISPLAY", ":7"), RUNTIME]),
            there
        ),
        Screen::WaylandGone(PathBuf::from("/run/user/1000/wayland-9"))
    );
    // Nothing answers anywhere: asked, not assumed.
    assert_eq!(
        screen(looked_up(&[("WAYLAND_DISPLAY", THERE)]), |_| false),
        Screen::WaylandGone(PathBuf::from(THERE))
    );
    // A display on another host is GPUI's to find out; one handed over as
    // an open connection is there already.
    assert_eq!(
        screen(looked_up(&[("DISPLAY", "far.example:10.0")]), |_| false),
        Screen::X11
    );
    assert_eq!(
        screen(
            looked_up(&[
                ("WAYLAND_DISPLAY", "wayland-9"),
                ("WAYLAND_SOCKET", "5"),
                RUNTIME
            ]),
            |_| false
        ),
        Screen::Wayland
    );
}

#[test]
fn the_number_of_an_x_server_on_this_machine_is_read_from_the_display() {
    for (display, number) in [
        (":0", Some(0)),
        (":12.0", Some(12)),
        ("unix:3", Some(3)),
        ("localhost:10.0", None),
        ("far.example:0", None),
        (":", None),
        (":x", None),
        (":-1", None),
        ("", None),
        ("/private/tmp/socket:0", None),
    ] {
        assert_eq!(local_x11(display), number, "{display:?}");
    }
}

/// The real question: somebody listens, or nobody does although the file
/// of the socket is still there.
///
/// Fails if `answers` looks at the file instead of connecting.
#[test]
fn a_socket_answers_only_while_somebody_listens() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("wayland-0");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(answers(&Door::Wayland(path.clone())));
    // The compositor is gone and its socket file stays, as after a crash.
    drop(listener);
    assert!(path.exists());
    // A program another test starts at this very moment has the listener for
    // as long as it takes from its fork to its exec: it is gone soon, and then
    // for good.
    let soon = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while answers(&Door::Wayland(path.clone())) {
        assert!(std::time::Instant::now() < soon, "it still answers");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!answers(&Door::Wayland(path)));
    assert!(!answers(&Door::Wayland(place.path().join("never-there"))));
}

/// The program itself with a `DISPLAY` nobody answers at: it ends at once
/// with a failing exit code and a sentence in the user's language, before
/// it has taken anything. Before, it went on to GPUI and ended in a panic
/// (exit code 101) with the lock, the sockets and the core in hand.
///
/// Fails without the question `start_checks::answers` in `main`.
#[test]
fn the_program_started_at_a_display_nobody_answers_ends_at_once_and_takes_nothing() {
    use std::os::unix::fs::PermissionsExt as _;
    // An X server with a number no machine has.
    let display = ":4094";
    assert!(!answers(&Door::X11(4094)), "no X server {display} here");
    for (language, locale) in [("de_DE.UTF-8", "de"), ("en_US.UTF-8", "en")] {
        let place = tempfile::tempdir().unwrap();
        let home = place.path().join("home");
        let runtime = place.path().join("run");
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(&runtime).unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_mimir"))
            .env_clear()
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", language)
            .env("DISPLAY", display)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the program starts");
        let code = ended_within(&mut child, Duration::from_secs(30));
        assert_eq!(code, Some(1), "{locale}: a failing exit code, no panic");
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
        let wanted = mimir_ui::text("cli.no_x11_server", locale).replace("%{display}", display);
        assert_eq!(said.trim_end(), format!("mimir: {wanted}"), "{locale}");
        for directory in [&home, &runtime] {
            let left: Vec<_> = std::fs::read_dir(directory).unwrap().collect();
            assert!(left.is_empty(), "{locale}: {left:?}");
        }
    }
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
        for directory in [&home, &runtime] {
            let left: Vec<_> = std::fs::read_dir(directory).unwrap().collect();
            assert!(left.is_empty(), "{locale}: {left:?}");
        }
    }
}

// The private directory of the login (`docs/SPEC.md`, "Start ohne
// Laufzeitverzeichnis"; finding P4 of the audit of 25 December 2026, as
// decided after the review of this branch, NT-M4: a fallback directory,
// no refusal to start).

const MINE: Looked = Looked {
    is_directory: true,
    is_link: false,
    owner: 1000,
    mode: 0o700,
};

/// Fails if `runtime_directory` in `src/start_checks.rs` lets one of
/// these through: the sockets of Mimir would then lie where somebody else
/// reaches them.
#[test]
fn only_a_directory_of_the_user_alone_is_the_private_directory_of_the_login() {
    let named = looked_up(&[RUNTIME]);
    let path = PathBuf::from("/run/user/1000");
    let found = |looked: Option<Looked>| runtime_directory(named, move |_| looked, 1000);

    assert_eq!(found(Some(MINE)), Ok(path.clone()));
    assert_eq!(found(None), Err(NoRuntime::NotADirectory(path.clone())));
    let file = Looked {
        is_directory: false,
        ..MINE
    };
    assert_eq!(
        found(Some(file)),
        Err(NoRuntime::NotADirectory(path.clone()))
    );
    let link = Looked {
        is_directory: false,
        is_link: true,
        ..MINE
    };
    assert_eq!(found(Some(link)), Err(NoRuntime::Link(path.clone())));
    let foreign = Looked { owner: 0, ..MINE };
    assert_eq!(found(Some(foreign)), Err(NoRuntime::Foreign(path.clone())));
    for mode in [0o750, 0o705, 0o701, 0o710, 0o777, 0o1777] {
        let open = Looked { mode, ..MINE };
        assert_eq!(
            found(Some(open)),
            Err(NoRuntime::Open(path.clone())),
            "{mode:o}"
        );
    }

    // Not named at all, empty, or not absolute.
    for variables in [
        looked_up(&[]),
        looked_up(&[("XDG_RUNTIME_DIR", "")]),
        looked_up(&[("XDG_RUNTIME_DIR", "run/user/1000")]),
    ] {
        assert_eq!(
            runtime_directory(variables, |_| Some(MINE), 1000),
            Err(NoRuntime::NotNamed)
        );
    }
}

/// A link at the place of the directory is no directory, with or without
/// a slash at the end of the name (finding NT-M4 of the review: with the
/// slash the system followed the link, and the link passed).
///
/// Fails if `look` stops cutting the slashes, or follows links.
#[test]
fn a_link_is_not_taken_for_the_directory_whatever_the_end_of_its_name() {
    let place = tempfile::tempdir().unwrap();
    let real = place.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = place.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(look(&real).is_some_and(|found| found.is_directory && !found.is_link));
    for name in ["link", "link/", "link//"] {
        let found = look(&place.path().join(name)).expect(name);
        assert!(found.is_link && !found.is_directory, "{name}: {found:?}");
    }
    assert_eq!(look(&place.path().join("nothing")), None);

    // And so says the rule for the variable, with the path without its
    // slash in the sentence.
    let user = mimir_ui::start_checks::own_user();
    let named = format!("{}/", link.display());
    let variable = move |name: &str| (name == "XDG_RUNTIME_DIR").then(|| named.clone());
    assert_eq!(
        runtime_directory(variable, look, user),
        Err(NoRuntime::Link(link))
    );
}

/// The fallback as the program makes it: made with mode 0700, and then
/// looked at, whoever made it. What is there already and is not right is
/// refused and left exactly as it is.
///
/// Fails if `made_fallback` stops looking after making, or if
/// `checked_fallback` takes a link, another mode or another owner.
#[test]
fn the_fallback_directory_is_made_private_and_a_wrong_one_is_refused_untouched() {
    use std::os::unix::fs::PermissionsExt as _;
    let user = mimir_ui::start_checks::own_user();
    let base = tempfile::tempdir().unwrap();
    let path = fallback_path(base.path(), user);
    assert_eq!(path, base.path().join(format!("mimir-rs-{user}")));

    // Not there: made, 0700, and taken. A second start takes it as it is.
    assert_eq!(made_fallback(base.path(), user), Ok(path.clone()));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o700);
    assert_eq!(made_fallback(base.path(), user), Ok(path.clone()));

    // Opened up by somebody: refused, and not repaired.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        made_fallback(base.path(), user),
        Err(NoFallback::WrongMode(path.clone()))
    );
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o755, "left as it was");

    // A link put there first, to a directory that would pass: refused.
    std::fs::remove_dir(&path).unwrap();
    let elsewhere = base.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    assert_eq!(
        made_fallback(base.path(), user),
        Err(NoFallback::NotADirectory(path.clone()))
    );
    assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none());

    // A file there: refused.
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, b"").unwrap();
    assert_eq!(
        made_fallback(base.path(), user),
        Err(NoFallback::NotADirectory(path.clone()))
    );

    // Made first by another user: refused (asked of the rule, since a
    // test cannot be two users).
    let theirs = Looked {
        owner: user.wrapping_add(1),
        ..MINE
    };
    assert_eq!(
        checked_fallback(&path, |_| Some(theirs), user),
        Err(NoFallback::Foreign(path.clone()))
    );
    // A base that is not there: nothing can be made.
    let missing = base.path().join("no-such-base");
    assert!(matches!(
        made_fallback(&missing, user),
        Err(NoFallback::NotMade(..))
    ));
}

/// The decision as a whole: the directory of the login where it is
/// usable, else the fallback with the reason, else no start.
///
/// Fails if `runtime` refuses where the fallback is good (the start
/// without `XDG_RUNTIME_DIR` would be gone again), or goes on where it is
/// not.
#[test]
fn without_a_usable_directory_of_the_login_the_fallback_is_used_and_said() {
    rust_i18n::set_locale("en");
    let fallback = PathBuf::from("/tmp/mimir-rs-1000");
    let good = || Ok(PathBuf::from("/tmp/mimir-rs-1000"));
    let named = looked_up(&[RUNTIME]);

    // Usable: nothing else is asked.
    let own = runtime(
        named,
        |_| Some(MINE),
        1000,
        || -> Result<PathBuf, NoFallback> { panic!("the fallback is not asked for") },
    );
    assert_eq!(own, Ok(Runtime::Own(PathBuf::from("/run/user/1000"))));
    assert_eq!(fallback_notice(&own.clone().unwrap()), None);
    let (changed, given_back) = changes_for_runtime(&own.unwrap(), named);
    assert!(changed.is_empty() && given_back.is_empty());

    // Not named: the fallback, with the reason, and the window says so.
    let bare = looked_up(&[("WAYLAND_DISPLAY", "wayland-0")]);
    let used = runtime(bare, |_| None, 1000, good).unwrap();
    assert_eq!(
        used,
        Runtime::Fallback {
            directory: fallback.clone(),
            instead_of: NoRuntime::NotNamed,
        }
    );
    let said = fallback_notice(&used).expect("a notice");
    assert!(said.contains("/tmp/mimir-rs-1000"), "{said}");
    assert!(said.contains("XDG_RUNTIME_DIR"), "{said}");
    // Mimir itself reads the fallback as its runtime directory; the panes
    // keep what the login had (nothing).
    let (changed, given_back) = changes_for_runtime(&used, bare);
    assert_eq!(
        changed,
        [(
            "XDG_RUNTIME_DIR".to_owned(),
            Some("/tmp/mimir-rs-1000".to_owned())
        )]
    );
    assert_eq!(given_back, [("XDG_RUNTIME_DIR".to_owned(), None::<String>)]);

    // Named but open to others: the fallback too, and a Wayland display
    // named in the old directory still means the same socket.
    let open = looked_up(&[RUNTIME, ("WAYLAND_DISPLAY", "wayland-0")]);
    let loose = Looked {
        mode: 0o755,
        ..MINE
    };
    let used = runtime(open, |_| Some(loose), 1000, good).unwrap();
    assert!(matches!(
        &used,
        Runtime::Fallback {
            instead_of: NoRuntime::Open(_),
            ..
        }
    ));
    let (changed, given_back) = changes_for_runtime(&used, open);
    assert!(changed.contains(&(
        "WAYLAND_DISPLAY".to_owned(),
        Some("/run/user/1000/wayland-0".to_owned())
    )));
    assert!(given_back.contains(&("WAYLAND_DISPLAY".to_owned(), Some("wayland-0".to_owned()))));
    assert!(given_back.contains(&(
        "XDG_RUNTIME_DIR".to_owned(),
        Some("/run/user/1000".to_owned())
    )));

    // Neither: no start, with both reasons in one sentence.
    let refused = runtime(
        bare,
        |_| None,
        1000,
        || Err(NoFallback::Foreign(PathBuf::from("/tmp/mimir-rs-1000"))),
    );
    let (instead_of, no_fallback) = refused.expect_err("neither directory can be used");
    let sentence = no_runtime_at_all(&instead_of, &no_fallback);
    for locale in ["de", "en"] {
        let text = mimir_ui::text("cli.no_runtime", locale);
        assert!(
            text.contains("%{why}") && text.contains("%{fallback}"),
            "{locale}"
        );
    }
    assert!(
        sentence.contains("/tmp/mimir-rs-1000") && !sentence.contains("%{"),
        "{sentence}"
    );
}

/// Finding P11 of the audit of 25 December 2026: a `HOME` or XDG variable
/// that is no UTF-8 counted as not set without a word.
///
/// Fails if `not_text` in `src/start_checks.rs` stops asking about one of
/// the variables that name a place.
#[test]
fn a_place_variable_that_is_no_text_is_named() {
    use mimir_ui::start_checks::{not_text, PLACE_VARIABLES};
    assert!(not_text(|_| true).is_empty());
    assert_eq!(not_text(|name| name != "HOME"), ["HOME"]);
    assert_eq!(not_text(|_| false), PLACE_VARIABLES);
    for name in ["HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME"] {
        assert!(PLACE_VARIABLES.contains(&name), "{name}");
    }
}
