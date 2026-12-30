//! The box of a pane, made for real by the built program (`docs/SPEC.md`,
//! "Laufzeit eines Panes"). Every test but the first two needs a machine that
//! makes boxes for ordinary users, asks the program whether this one does,
//! and says so as a skip where it does not.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::instance::Instance;
use mimir_core::pane_box::Boxes;
use mimir_core::pty::{Pty, PtyCommand, PtyEvent, PtySize};
use mimir_proto::Exit;
use mimir_testkit::programs::running_with as running;
use mimir_testkit::skip;
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const SIZE: PtySize = PtySize {
    columns: 100,
    rows: 30,
};
const PATIENCE: Duration = Duration::from_secs(20);

fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mimir"))
}

/// A home, a runtime directory and a place for tmux, each with something in
/// it that no program in a box may see.
struct Place(tempfile::TempDir);

impl Place {
    fn new() -> Self {
        // Not below `/tmp`: a box has one of its own.
        let place = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"));
        let place = Self(place.expect("a directory"));
        let variable = |name: &str| place.variable(name);
        let mimir = Instance::PRODUCTION;
        for directory in [
            mimir.data(variable),
            mimir.vault(variable),
            mimir.state(variable),
            mimir.runtime(variable),
        ] {
            let directory = directory.expect("a place");
            std::fs::create_dir_all(&directory).expect("made");
            std::fs::write(directory.join("seen-from-inside"), "x").expect("written");
        }
        let server = mimir.tmux_socket(variable, mimir_core::own_user());
        std::fs::create_dir_all(server.parent().expect("a directory")).expect("made");
        std::fs::write(server, "x").expect("written");
        place
    }

    fn variable(&self, name: &str) -> Option<String> {
        let at = |name: &str| self.0.path().join(name).to_str().map(str::to_owned);
        match name {
            "HOME" => at("home"),
            "XDG_RUNTIME_DIR" => at("run"),
            "TMUX_TMPDIR" => at("tmux"),
            _ => None,
        }
    }

    fn boxes(&self) -> Boxes {
        Boxes::new(program(), |name| self.variable(name))
    }

    /// Whether this machine makes boxes; says a skip where it does not.
    fn can(&self) -> bool {
        match self.boxes().can() {
            Ok(()) => true,
            // Only the machine's own no is a reason to skip.
            Err(why) => {
                assert!(why.is_machines(), "a box failed: {}", why.word());
                skip(&format!("this machine makes no box: {}", why.word()));
                false
            }
        }
    }

    /// Starts a script in a box, in a terminal as a pane has one. Without an
    /// agent for `ssh`: that of whoever runs the tests may lie in `/tmp`.
    fn start(&self, script: &str) -> (Pty, Receiver<PtyEvent>) {
        self.start_with_agent(script, "")
    }

    /// The same, with this as the socket of the agent.
    fn start_with_agent(&self, script: &str, agent: &str) -> (Pty, Receiver<PtyEvent>) {
        let words = ["/bin/sh", "-c", script].map(str::to_owned).to_vec();
        let words = self.boxes().command(words).expect("a command");
        let mut command = PtyCommand::new(&words[0]);
        for word in &words[1..] {
            command = command.arg(word);
        }
        for name in ["HOME", "XDG_RUNTIME_DIR", "TMUX_TMPDIR"] {
            command = command.env(name, self.variable(name).expect("a place"));
        }
        command = command
            .env("TMUX", "/x,1,0")
            .env("DISPLAY", ":9")
            .env("SSH_AUTH_SOCK", agent);
        Pty::spawn(command, SIZE).expect("a terminal")
    }

    /// What a script says in a box, and how the box ends.
    async fn says(&self, script: &str) -> (String, Exit) {
        let (_pty, mut events) = self.start(script);
        let (said, exit) = to_the_end(&mut events).await;
        (String::from_utf8_lossy(&said).replace("\r\n", "\n"), exit)
    }
}

/// Everything that is said until the program has ended.
async fn to_the_end(events: &mut Receiver<PtyEvent>) -> (Vec<u8>, Exit) {
    let mut said = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(PtyEvent::Output(bytes))) => said.extend(bytes),
            Ok(Some(PtyEvent::Exited(exit))) => return (said, exit),
            Ok(Some(_)) => {}
            Ok(None) => panic!("no end: {}", String::from_utf8_lossy(&said)),
            Err(_) => panic!("too late: {}", String::from_utf8_lossy(&said)),
        }
    }
}

/// Reads on until this text was said.
async fn until(events: &mut Receiver<PtyEvent>, text: &str) -> Vec<u8> {
    let mut said: Vec<u8> = Vec::new();
    loop {
        let found = said.windows(text.len()).any(|part| part == text.as_bytes());
        if found {
            return said;
        }
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(PtyEvent::Output(bytes))) => said.extend(bytes),
            other => panic!("{other:?} after {}", String::from_utf8_lossy(&said)),
        }
    }
}

/// Fails if a box that cannot be made (here: there is no terminal) starts its
/// program without one, or says nothing.
#[test]
fn a_box_that_is_not_made_runs_nothing_and_says_why() {
    let place = tempfile::tempdir().expect("a directory");
    let marker = place.path().join("ran");
    let ended = Command::new(program())
        .args(["box", "--", "touch"])
        .arg(&marker)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .expect("it starts");
    assert_eq!(ended.status.code(), Some(125));
    assert!(!marker.exists(), "the program ran without a box");
    let said = String::from_utf8_lossy(&ended.stderr);
    assert!(said.contains("was not started"), "{said}");
}

/// Fails if arguments that are not complete start anything, or if the part
/// that runs inside can be started without a box around it.
#[test]
fn nothing_runs_for_wrong_arguments_or_without_the_outer_process() {
    let place = tempfile::tempdir().expect("a directory");
    let marker = place.path().join("ran");
    for before in [&["box", "touch"][..], &["box", "--first", "/", "touch"]] {
        let ended = Command::new(program())
            .args(before)
            .arg(&marker)
            .stdin(Stdio::null())
            .output()
            .expect("it starts");
        assert_eq!(ended.status.code(), Some(125), "{before:?}");
        assert!(!marker.exists(), "{before:?}");
    }
}

/// Fails if one of the places of the plan is not covered: take a line out of
/// `pane_box/plan.rs`, or the `cover` out of `walls.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_a_box_sees_neither_tmux_nor_mimirs_files() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let variable = |name: &str| place.variable(name);
    let mimir = Instance::PRODUCTION;
    let user = mimir_core::own_user();
    let count = |path: &Path| format!("ls -A '{}' | grep -vx claude | wc -l;", path.display());
    let server = mimir.tmux_socket(variable, user);
    let script = [
        count(server.parent().expect("a directory")),
        count(&mimir.data(variable).expect("a place")),
        count(&mimir.vault(variable).expect("a place")),
        count(&mimir.state(variable).expect("a place")),
        format!("ls -A /tmp/tmux-{user} 2>/dev/null | wc -l;"),
        format!("ls -A /run/user/{user}/systemd 2>/dev/null | wc -l;"),
    ]
    .concat();
    let (said, exit) = place.says(&script).await;
    assert_eq!(said, "0\n0\n0\n0\n0\n0\n");
    assert_eq!(exit, Exit::Code(0));

    // The sockets stay where a program of the pane looks for them.
    let sockets = mimir.runtime(variable).expect("a place");
    let script = format!("cat '{}/seen-from-inside'", sockets.display());
    assert_eq!(place.says(&script).await.0, "x");

    // And nothing can be written into what is covered.
    let data = mimir.data(variable).expect("a place");
    let script = format!("touch '{}/new' 2>/dev/null; echo $?", data.display());
    assert_eq!(place.says(&script).await.0, "1\n");
}

/// Finding N1. Fails if no box is made where GnuPG's agent is the agent of
/// `ssh`, whose socket lies in a directory that is let in anyway: take the
/// loop over `kept` out of `below` in `plan.rs` and the look at what is there
/// out of `put_in` in `walls.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_is_made_where_gnupg_is_the_agent_of_ssh() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    // A short name: a path of a socket has room for 107 bytes.
    let gnupg = place.0.path().join("run/gnupg");
    std::fs::create_dir_all(&gnupg).expect("made");
    let socket = gnupg.join("s");
    if let Err(error) = std::os::unix::net::UnixListener::bind(&socket) {
        skip(&format!("no socket at {}: {error}", socket.display()));
        return;
    }
    let script = "test -S \"$SSH_AUTH_SOCK\" && echo there";
    let agent = socket.to_str().expect("a text");
    let (_pty, mut events) = place.start_with_agent(script, agent);
    let (said, exit) = to_the_end(&mut events).await;
    let said = String::from_utf8_lossy(&said).into_owned();
    assert_eq!((said.trim(), exit), ("there", Exit::Code(0)));
}

/// Findings A1, A3 and A4. Fails if a program in a box can put something of
/// its own in the place of Mimir's sockets or programs, or can move the
/// directories above what is covered: take `put_in`'s `close_mount`, `hold`
/// or `close` out of `walls.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_a_box_moves_and_replaces_nothing_of_mimirs() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let variable = |name: &str| place.variable(name);
    let sockets = Instance::PRODUCTION.runtime(variable).expect("a place");
    let home = variable("HOME").expect("a home");
    let mimir = program();
    let mimir = mimir.display();
    let socket = sockets.join("seen-from-inside");
    let socket = socket.display();
    let tries = [
        format!("rm -f '{socket}'"),
        format!("mv '{socket}' '{socket}.x'"),
        format!("touch '{}/new.sock'", sockets.display()),
        format!("mv '{home}/.local/share' '{home}/.local/x'"),
        format!("mv '{home}/.local' '{home}/x'"),
        format!("mv '{home}/.config' '{home}/x'"),
        format!("rm -f '{mimir}'"),
        format!("mv '{mimir}' '{mimir}.x'"),
        format!("touch '{mimir}'"),
    ];
    let script: String = tries
        .iter()
        .map(|one| format!("{one} 2>/dev/null && echo done || echo refused; "))
        .collect();
    let (said, _) = place.says(&script).await;
    let expected = "refused\n".repeat(tries.len());
    assert_eq!(said, expected, "{tries:#?}");
    // And the home is still the user's to write in.
    let script = format!("touch '{home}/mine' && echo done");
    assert_eq!(place.says(&script).await.0, "done\n");
}

/// Finding A9, by the built program: `unshare -r` makes this user root of a
/// namespace, as in a container. Fails if a box is made for root.
#[test]
fn for_root_no_box_is_made_and_the_program_says_that_it_is_root() {
    let place = Place::new();
    if !place.can() || mimir_testkit::programs::need("unshare").is_none() {
        return;
    }
    let mut tried = Command::new("unshare");
    tried.arg("-r").arg(program()).args(["box", "--try"]);
    for name in ["HOME", "XDG_RUNTIME_DIR", "TMUX_TMPDIR"] {
        tried.env(name, place.variable(name).expect("a place"));
    }
    let ended = tried.stdin(Stdio::null()).output().expect("it starts");
    assert_eq!(ended.status.code(), Some(125));
    let said = String::from_utf8_lossy(&ended.stdout).into_owned();
    assert!(said.starts_with("root "), "{said}");
}

/// Fails if a box shares `/tmp` or `/dev/shm`, or if its own is left behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_has_a_tmp_of_its_own_and_takes_it_away() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let word = format!("mimir-test-{}", std::process::id());
    let outside = Path::new("/tmp").join(format!("{word}-outside"));
    std::fs::write(&outside, "x").expect("written");
    let script = format!(
        "ls -A /tmp | wc -l; ls -A /dev/shm | wc -l; echo x > /tmp/{word}; cat /tmp/{word}"
    );
    let (said, exit) = place.says(&script).await;
    std::fs::remove_file(&outside).expect("removed");
    assert_eq!((said.as_str(), exit), ("0\n0\nx\n", Exit::Code(0)));
    assert!(!Path::new("/tmp").join(&word).exists());
    assert_eq!(left_in_tmp(&word), 0, "the box left its directory behind");
}

/// The directories in `/tmp` in which a program made this file.
fn left_in_tmp(word: &str) -> usize {
    std::fs::read_dir("/tmp")
        .expect("/tmp")
        .flatten()
        .filter(|entry| entry.path().join(word).exists())
        .count()
}

/// Finding N7. Fails if the box of a program that does not care about the
/// hang-up leaves its `/tmp` behind: with as long inside (`AFTER_THE_TERMINAL`
/// in `relay.rs`) as the core gives the outer process (`HANGUP_GRACE` in
/// `pty.rs`). That the program itself ends is no proof here, the core sees to
/// that; for a session of tmux see `pane_box_tmux.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_ignores_the_end_of_its_pane_leaves_nothing_in_tmp() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let word = format!("8{}", std::process::id());
    let script =
        format!("trap '' HUP TERM INT; echo x > /tmp/{word}; echo ready; exec sleep {word}");
    let (pty, mut events) = place.start(&script);
    until(&mut events, "ready").await;
    assert_eq!(left_in_tmp(&word), 1, "its own `/tmp` lies there meanwhile");
    drop(events);
    pty.close();
    let began = std::time::Instant::now();
    while running(&word) > 0 || left_in_tmp(&word) > 0 {
        assert!(began.elapsed() < PATIENCE, "it runs on, or left its files");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Fails if the box has the `/proc` or the terminals of outside, or if a
/// process outside can be reached by its number.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_a_box_knows_only_its_own_processes_and_terminal() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let me = std::process::id();
    // A number in the box may by chance be the one of this test outside: the
    // command line tells them apart.
    let script = format!(
        "tr '\\0' ' ' < /proc/1/cmdline | cut -d' ' -f1-3; \
         ls -d /proc/[0-9]* | wc -l; \
         ls /dev/pts | tr '\\n' ' '; echo; \
         tty; \
         kill -0 {me} 2>/dev/null || echo unreachable; \
         echo ${{TMUX:-none}} ${{DISPLAY:-none}}"
    );
    let (said, _) = place.says(&script).await;
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines[0], "mimir box --first");
    let processes: usize = lines[1].trim().parse().expect("a number");
    assert!(processes <= 5, "{said}");
    assert_eq!(lines[2].trim(), "0 ptmx");
    assert_eq!(lines[3], "/dev/pts/0");
    assert_eq!(lines[4], "unreachable");
    assert_eq!(lines[5], "none none");
}

/// Fails if the relay changes, drops or adds a byte in either direction: a
/// program that echoes every byte there is gives them back.
#[tokio::test(flavor = "multi_thread")]
async fn every_byte_passes_the_relay_unchanged_both_ways() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let bytes: Vec<u8> = (0..=255).cycle().take(1024).collect();
    let (pty, mut events) = place.start("stty raw -echo; echo ready; head -c 1024");
    let before = until(&mut events, "ready\n").await;
    assert!(before.ends_with(b"ready\n"), "raw: no \\r is added");
    pty.try_write(bytes.clone()).expect("taken");
    let (said, exit) = to_the_end(&mut events).await;
    assert!(said == bytes, "{} of {} bytes", said.len(), bytes.len());
    assert_eq!(exit, Exit::Code(0));
}

/// Fails if the terminal inside does not begin with the size of the pane, or
/// does not follow it.
#[tokio::test(flavor = "multi_thread")]
async fn the_size_of_the_pane_reaches_the_program() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let script = "trap 'stty size; exit 0' WINCH; stty size; echo ready; \
                  while :; do sleep 0.1; done";
    let (pty, mut events) = place.start(script);
    let before = until(&mut events, "ready").await;
    let before = String::from_utf8_lossy(&before).into_owned();
    assert!(before.contains("30 100"), "{before}");
    let size = PtySize {
        columns: 77,
        rows: 21,
    };
    pty.resize(size).expect("a size");
    let (said, exit) = to_the_end(&mut events).await;
    let said = String::from_utf8_lossy(&said).into_owned();
    assert!(said.contains("21 77"), "{said}");
    assert_eq!(exit, Exit::Code(0));
}

/// Fails if the code of the program is lost on its way through two
/// processes, or if a program that is missing looks like one that ended well.
#[tokio::test(flavor = "multi_thread")]
async fn the_box_ends_as_its_program_ends() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    assert_eq!(place.says("exit 7").await.1, Exit::Code(7));
    assert_eq!(place.says("kill -TERM $$").await.1, Exit::Code(143));
    assert_eq!(place.says("exec /nonexistent/x").await.1, Exit::Code(127));
}

/// Fails if `Ctrl-C` does nothing to a program that has no handler for it: as
/// process 1 of the box it would not end.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_ends_a_program_without_a_handler() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let (pty, mut events) = place.start("echo ready; exec sleep 1000");
    until(&mut events, "ready").await;
    // The shell has said it a moment before it becomes the other program.
    tokio::time::sleep(Duration::from_millis(200)).await;
    pty.try_write(vec![3]).expect("taken");
    let (_, exit) = to_the_end(&mut events).await;
    assert_eq!(exit, Exit::Code(130));
}

/// A script that starts Mimir in the background has it ignore `Ctrl-C`, and every
/// program inherits that. Fails if one in a box does (`start_on_its_terminal`).
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_ends_a_program_also_where_mimir_was_started_to_ignore_it() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let words = ["/bin/sh", "-c", "echo ready; exec sleep 1000"];
    let words = words.map(str::to_owned).to_vec();
    let words = place.boxes().command(words).expect("a command");
    let mut command = PtyCommand::new("/bin/sh")
        .arg("-c")
        .arg("trap '' INT; exec \"$@\"")
        .arg("sh");
    for word in &words {
        command = command.arg(word);
    }
    for name in ["HOME", "XDG_RUNTIME_DIR", "TMUX_TMPDIR"] {
        command = command.env(name, place.variable(name).expect("a place"));
    }
    let command = command.env("SSH_AUTH_SOCK", "");
    let (pty, mut events) = Pty::spawn(command, SIZE).expect("a terminal");
    until(&mut events, "ready").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    pty.try_write(vec![3]).expect("taken");
    let (_, exit) = to_the_end(&mut events).await;
    assert_eq!(exit, Exit::Code(130));
}

/// Fails if something of a box runs on after its program has ended, or after
/// its pane has gone: the number is one no other process sleeps for.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_of_a_box_outlives_it() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let word = format!("9{}", std::process::id());
    let script = format!("(setsid sleep {word} &); sleep 0.3; exit 0");
    assert_eq!(place.says(&script).await.1, Exit::Code(0));
    assert_eq!(running(&word), 0, "it was orphaned and runs on");

    let (pty, mut events) = place.start(&format!("echo ready; exec sleep {word}"));
    until(&mut events, "ready").await;
    drop(events);
    pty.close();
    let began = std::time::Instant::now();
    while running(&word) > 0 {
        assert!(began.elapsed() < PATIENCE, "it runs on without a pane");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What a box has in a directory, by name.
async fn listed(place: &Place, directory: &str) -> Vec<String> {
    let script = format!("ls -A '{directory}' 2>/dev/null");
    let (said, _) = place.says(&script).await;
    said.lines().map(str::to_owned).collect()
}

/// The rule for the devices and the services of the machine ("Warum die Box
/// ab Werk noch aus ist"): the box lets in a list, and everything else is
/// not there. Walks the box from inside. Fails for a name nobody let in: take
/// the cover on `/dev` or on `/run` out of `pane_box/plan.rs`
/// (`of_the_machine`), or let a name more in there without saying it here.
#[tokio::test(flavor = "multi_thread")]
async fn of_the_devices_and_services_only_what_is_let_in_is_there() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let mut devices = listed(&place, "/dev").await;
    devices.sort();
    let every_program_needs = [
        "fd", "full", "null", "ptmx", "pts", "random", "shm", "stderr", "stdin", "stdout", "tty",
        "urandom", "zero",
    ];
    assert_eq!(devices, every_program_needs, "the devices of a box");
    // And they work: a device behind a mount that forbids devices opens not.
    let script = "echo x > /dev/null && head -c 1 /dev/zero | wc -c && \
                  head -c 4 /dev/urandom | wc -c && test -t 0 < /dev/tty && \
                  readlink /dev/fd && echo ok > /dev/stdout";
    let (said, exit) = place.says(script).await;
    let said: Vec<&str> = said.lines().map(str::trim).collect();
    assert_eq!(said, ["1", "4", "/proc/self/fd", "ok"]);
    assert_eq!(exit, Exit::Code(0));

    let user = mimir_core::own_user().to_string();
    let services = [
        "systemd",
        "NetworkManager",
        "resolvconf",
        "avahi-daemon",
        "nscd",
        "utmp",
        "udev",
        "media",
        "wrappers",
        "setuid-programs",
        "privileged",
        "user",
        "current-system",
        "booted-system",
        "opengl-driver",
        "opengl-driver-32",
    ];
    // Where the file with the servers for names lies there, its directories
    // are there with it.
    let servers = std::fs::canonicalize("/etc/resolv.conf").ok();
    let of_servers = servers
        .as_deref()
        .and_then(|file| file.strip_prefix("/run").ok())
        .and_then(|below| below.components().next())
        .map(|first| first.as_os_str().to_string_lossy().into_owned());
    for name in listed(&place, "/run").await {
        let is_let_in = services.contains(&name.as_str()) || of_servers.as_ref() == Some(&name);
        assert!(is_let_in, "/run/{name} is seen in a box");
    }
    for name in listed(&place, "/run/systemd").await {
        assert!(["resolve", "userdb"].contains(&name.as_str()), "{name}");
    }
    for name in listed(&place, "/run/user").await {
        assert_eq!(name, user, "the directory of another login");
    }
    // The bus of the system by its two names.
    let script = "test -e /run/dbus/system_bus_socket || test -e /var/run/dbus/system_bus_socket; \
                  echo $?";
    assert_eq!(place.says(script).await.0, "1\n");
}

/// The names at which programs of this machine have sockets right now.
fn listening_now() -> Vec<String> {
    let listing = std::fs::read_to_string("/proc/net/unix").expect("the sockets of the machine");
    // Seven fields, with more than one blank between some, then the name to
    // the end of the line.
    let name = |line: &str| {
        let mut rest = line;
        for _ in 0..7 {
            rest = rest.trim_start_matches(' ');
            rest = &rest[rest.find(' ')?..];
        }
        let name = rest.strip_prefix(' ')?;
        name.starts_with('/').then(|| name.to_owned())
    };
    listing.lines().filter_map(name).collect()
}

/// The rule for whoever listens: of the sockets with a name that were there
/// when the box was made, a program in it reaches those that are let in and
/// no other, wherever they lie. Walks the list of the system from inside.
/// Fails for one nobody let in: take `plan.sockets` out of `walls.rs`
/// (`lay_out`), or the two covers of `of_the_machine` out of `plan.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_a_box_reaches_no_socket_that_is_not_let_in() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    // One in the home that a box must not reach, there before the box is.
    let home = PathBuf::from(place.variable("HOME").expect("a home"));
    std::fs::create_dir_all(&home).expect("made");
    let outside = home.join("s");
    let Ok(_listener) = std::os::unix::net::UnixListener::bind(&outside) else {
        skip(&format!("no socket at {}", outside.display()));
        return;
    };
    let before = listening_now();
    assert!(
        before.iter().any(|name| Path::new(name) == outside),
        "the system lists it"
    );
    // Every socket with a name the system lists that is one inside as well.
    let script = "while read -r a b c d e f g name; do \
                  case \"$name\" in /*) test -S \"$name\" && echo \"$name\";; esac; \
                  done < /proc/net/unix; echo end";
    let (said, exit) = place.says(script).await;
    assert_eq!(exit, Exit::Code(0));
    assert!(said.ends_with("end\n"), "{said}");

    let variable = |name: &str| place.variable(name);
    let user = mimir_core::own_user();
    let sockets = Instance::PRODUCTION.runtime(variable).expect("a place");
    let mimirs = sockets.file_name().expect("a name").to_string_lossy();
    let login = format!("/run/user/{user}");
    let is_let_in = |name: &str| {
        let path = Path::new(name);
        // The sockets of a Mimir for its panes and the agent of GnuPG, in
        // the directory of the login of the system or of this test.
        let in_login = [Path::new(&login), sockets.parent().expect("a directory")]
            .iter()
            .any(|base| {
                let below = path.strip_prefix(base).ok();
                let first = below.and_then(|below| below.components().next());
                first.is_some_and(|first| {
                    let first = first.as_os_str().to_string_lossy();
                    first == "gnupg" || first == mimirs || first.starts_with(&format!("{mimirs}-"))
                })
            });
        // What looks up names of machines and users.
        let looks_up = [
            "/run/systemd/resolve",
            "/run/systemd/userdb",
            "/run/avahi-daemon/socket",
            "/run/nscd/socket",
        ]
        .iter()
        .any(|allowed| path.starts_with(allowed));
        in_login || looks_up
    };
    for name in said.lines().filter(|line| *line != "end") {
        // What began to listen after the box was made is not its promise.
        if before.iter().any(|known| known == name) {
            assert!(is_let_in(name), "{name} is reached from a box");
        }
    }
    assert!(
        !said.lines().any(|name| Path::new(name) == outside),
        "the socket in the home is reached"
    );
}
