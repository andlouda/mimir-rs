//! What a program in a box reaches of the devices, the services and the
//! sockets of this machine, walked from inside a real one (`docs/SPEC.md`,
//! "Wie die Box gebaut ist", "Wer lauscht"). Each test needs a machine that
//! makes boxes for ordinary users, and says a skip where it does not.

use std::path::{Path, PathBuf};

use mimir_core::instance::Instance;
use mimir_proto::Exit;
use mimir_testkit::skip;

#[path = "support/pane_box.rs"]
mod support;

use support::{reaches, with_a_socket, Place};

/// What a box has in a directory, by name.
async fn listed(place: &Place, directory: &str) -> Vec<String> {
    // One name a line: to a terminal `ls` writes them beside each other.
    let script = format!("ls -1A '{directory}' 2>/dev/null");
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
    let listing = std::fs::read("/proc/net/unix").expect("the sockets of the machine");
    let listing = String::from_utf8_lossy(&listing);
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

/// What looks up names of machines and users, by the names the C library has
/// for it: what a box lets in beside what is the user's own.
const LOOK_UP_NAMES: [&str; 7] = [
    "/run/systemd/resolve/io.systemd.Resolve",
    "/run/avahi-daemon/socket",
    "/run/nscd/socket",
    "/run/systemd/userdb/io.systemd.Multiplexer",
    "/run/systemd/userdb/io.systemd.DynamicUser",
    "/run/systemd/userdb/io.systemd.Home",
    "/var/lib/sss/pipes/nss",
];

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
        in_login || LOOK_UP_NAMES.contains(&name)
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

/// Finding M2. Fails if names of machines or users are not found in a box, or
/// if a socket the C library asks for them is there outside and covered
/// inside: take `LOOK_UP_NAMES` out of `is_let_in` in `plan.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn names_of_machines_and_users_are_found_in_a_box() {
    let place = Place::new();
    if !place.can() {
        return;
    }
    let user = mimir_core::own_user();
    let script = format!(
        "getent hosts localhost >/dev/null; echo $?; getent passwd {user} | cut -d: -f3"
    );
    assert_eq!(place.says(&script).await.0, format!("0\n{user}\n"));
    let is_socket = |name: &&str| {
        use std::os::unix::fs::FileTypeExt;
        std::fs::metadata(name).is_ok_and(|about| about.file_type().is_socket())
    };
    for name in LOOK_UP_NAMES.iter().copied().filter(is_socket) {
        let script = format!("test -S '{name}'; echo $?");
        assert_eq!(place.says(&script).await.0, "0\n", "{name}");
    }
}

/// Finding H1, the case of `ssh`: it binds its control socket to a made-up
/// name, links that to the real one and removes the first. The list of the
/// system has the name that is gone. Fails if only the list counts: take
/// `search.below` out of `listeners.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_got_its_name_by_a_link_is_not_reached() {
    let Some((place, home, _listener)) = with_a_socket("c/m.tmp".as_ref()) else {
        return;
    };
    std::fs::hard_link(home.join("c/m.tmp"), home.join("c/m")).expect("linked");
    std::fs::remove_file(home.join("c/m.tmp")).expect("removed");
    assert!(!reaches(&place, "c/m").await);
}

/// Finding H1: a program in an older box can rename the directory above a
/// cover. Fails if the socket is reached under the new name, also where
/// another directory lies at the old one: stop looking beside it in
/// `places_of` of `listeners.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_in_a_renamed_directory_is_not_reached() {
    let Some((place, home, _listener)) = with_a_socket("d/s".as_ref()) else {
        return;
    };
    std::fs::rename(home.join("d"), home.join("e")).expect("renamed");
    assert!(!reaches(&place, "e/s").await);
    std::fs::create_dir(home.join("d")).expect("made");
    assert!(!reaches(&place, "e/s").await);
}

/// What the search for sockets does not find: a directory that was moved
/// further away than it goes. The name is there in the box, and the guard
/// holds it (finding L11: this test only looked whether it is there). Fails if
/// the search finds it, then the sentences of `docs/SPEC.md` are to be
/// changed; or if a program gets through to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_was_moved_far_away_is_seen_and_not_reached() {
    let Some((place, home, listener)) = with_a_socket("d/s".as_ref()) else {
        return;
    };
    std::fs::create_dir_all(home.join("f/a/r")).expect("made");
    std::fs::rename(home.join("d"), home.join("f/a/r/d")).expect("moved");
    assert!(reaches(&place, "f/a/r/d/s").await);
    if !std::path::Path::new("/usr/bin/python3").exists() {
        mimir_testkit::skip("no python3 to connect with");
        return;
    }
    let code = r#"
import os, socket
s = socket.socket(socket.AF_UNIX)
try:
    s.connect(os.environ["HOME"] + "/f/a/r/d/s"); print("reached")
except OSError as e:
    print(e.errno)
"#;
    std::fs::write(home.join("try.py"), code).expect("written");
    let (said, _) = place.says("python3 -I \"$HOME/try.py\"").await;
    assert_eq!(said, "13\n");
    listener.set_nonblocking(true).expect("set");
    if let Ok((mut touched, _)) = listener.accept() {
        let mut byte = [0_u8; 1];
        let read = std::io::Read::read(&mut touched, &mut byte);
        assert!(matches!(read, Ok(0) | Err(_)), "a byte arrived");
    }
}

/// Findings M4 and L4. Fails if a socket whose name is no text, or has a line
/// break in it, stops every box or stays reachable: read the list as text
/// again, or drop the lines that are none of the system's.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_with_an_odd_name_is_covered_like_every_other() {
    use std::os::unix::ffi::OsStrExt;
    for (name, printed) in [
        (&b"a\xffb"[..], "a\\377b"),
        (&b"two\nlines"[..], "two\\nlines"),
    ] {
        let name = std::ffi::OsStr::from_bytes(name);
        let Some((place, _home, _listener)) = with_a_socket(name) else {
            return;
        };
        // The way the script names it leads there from outside.
        let outside = place.0.path().join("home").join(name);
        assert!(outside.exists());
        assert!(!reaches(&place, printed).await, "{printed}");
        let there = format!("test -e \"$HOME/$(printf '{printed}')\"; echo $?");
        let (said, _) = place.says(&there).await;
        assert_eq!(said, "0\n", "the cover lies at that name");
    }
}
