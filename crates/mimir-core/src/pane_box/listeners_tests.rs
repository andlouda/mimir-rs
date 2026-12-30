use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::net::UnixListener;

use super::*;

/// A list as the system writes it, with a socket at each of these names.
fn listing(names: &[&Path]) -> Vec<u8> {
    let mut list = b"Num       RefCount Protocol Flags    Type St Inode Path\n".to_vec();
    for name in names {
        list.extend_from_slice(b"0000000000000000: 00000002 00000000 00010000 0001 01 21837 ");
        list.extend_from_slice(name.as_os_str().as_bytes());
        list.push(b'\n');
    }
    list
}

/// A directory of the test's own, without a link in its path, and below another
/// one of its own: the search looks beside a directory too, and there lies
/// what others have in `/tmp`. Short, for a path of a socket has room for 107
/// bytes.
fn place() -> (tempfile::TempDir, PathBuf) {
    let place = tempfile::tempdir().unwrap();
    let at = std::fs::canonicalize(place.path()).unwrap().join("p");
    std::fs::create_dir(&at).unwrap();
    (place, at)
}

fn asked(list: &[u8], always: &[PathBuf], limits: Limits) -> io::Result<Vec<PathBuf>> {
    let question = Question {
        always,
        is_shown: &|_| true,
    };
    found(list, &question, limits)
}

/// What is found where the system lists sockets at these names.
fn found_for(names: &[&Path]) -> Vec<PathBuf> {
    asked(&listing(names), &[], LIMITS).expect("the names")
}

/// Fails if a name is cut at a blank, if a socket without a name or one in no
/// directory counts, or if the head of the list is read as a socket.
#[test]
fn the_names_of_sockets_are_read_to_the_end_of_the_line() {
    let listing = b"\
Num       RefCount Protocol Flags    Type St Inode Path
0000000000000000: 00000002 00000000 00010000 0001 01 21837 /run/dbus/system_bus_socket
0000000000000000: 00000002 00000000 00010000 0001 01 30112 @/tmp/.X11-unix/X0
0000000000000000: 00000003 00000000 00000000 0001 03 40991
0000000000000000: 00000002 00000000 00010000 0001 01 51077 /home/u/my project/dev.sock
0000000000000000: 00000002 00000000 00000000 0002 01   178 relative.sock
0000000000000000: 00000002 00000000 00010000 0001 01 21837 /run/dbus/system_bus_socket
";
    assert_eq!(
        names_of_sockets(listing).unwrap(),
        [
            Path::new("/run/dbus/system_bus_socket"),
            Path::new("/home/u/my project/dev.sock"),
        ]
    );
}

/// Findings M4 and L4. Fails if a name that is no text stops every box, if one
/// with a line break is cut there and its socket stays reachable, or if a list
/// that is none counts as one without sockets.
#[test]
fn a_name_is_read_whatever_bytes_it_is_made_of() {
    let odd = [
        Path::new(std::ffi::OsStr::from_bytes(b"/home/u/a\xff\xfeb")),
        Path::new("/home/u/two\nlines and\n\nmore"),
        Path::new("/home/u/ends in one\n"),
        Path::new("/home/u/after"),
    ];
    assert_eq!(names_of_sockets(&listing(&odd)).unwrap(), odd);
    // One in no directory keeps its second line to itself.
    let abstract_one = [Path::new("@x\n/home/u/planted"), odd[3]];
    assert_eq!(names_of_sockets(&listing(&abstract_one)).unwrap(), [odd[3]]);

    assert!(names_of_sockets(&listing(&[])).unwrap().is_empty());
    let mut torn = listing(&[]);
    torn.extend_from_slice(b"no line of the system\n");
    for unread in [&b""[..], b"\n", b"something else\n", &torn] {
        assert!(names_of_sockets(unread).is_err(), "{unread:?}");
    }
    assert!(asked(b"", &[], LIMITS).is_err());
}

/// Finding H1, the case of `ssh`: bound to a made-up name, linked to the real
/// one, and the first name removed. Fails if only what is listed counts: take
/// `search.below` out of `found`.
#[test]
fn a_socket_is_found_under_the_name_it_was_linked_to() {
    let (_place, at) = place();
    let bound = at.join("cm-host.Xy12");
    let _listener = UnixListener::bind(&bound).unwrap();
    std::fs::hard_link(&bound, at.join("cm-host")).unwrap();
    std::fs::remove_file(&bound).unwrap();
    std::fs::write(at.join("a-file"), "x").unwrap();
    assert_eq!(found_for(&[&bound]), [bound.clone(), at.join("cm-host")]);
}

/// Finding H1. Fails if a socket is lost whose directory was renamed, alone
/// or with another one put in its place: stop looking beside it in
/// `places_of`.
#[test]
fn a_socket_is_found_in_its_directory_that_was_renamed() {
    let (_place, at) = place();
    std::fs::create_dir(at.join("d")).unwrap();
    let bound = at.join("d/s");
    let _listener = UnixListener::bind(&bound).unwrap();
    std::fs::rename(at.join("d"), at.join("e")).unwrap();
    let now = at.join("e/s");
    assert!(found_for(&[&bound]).contains(&now), "renamed");
    std::fs::create_dir(at.join("d")).unwrap();
    assert!(found_for(&[&bound]).contains(&now), "and replaced");
}

/// The gap `docs/SPEC.md` names ("Wer lauscht", "Die Grenze", 2). Not a wish:
/// if this fails the search reaches further than is said there, and the
/// sentences are to be changed with it.
#[test]
fn a_directory_that_was_moved_far_away_is_the_gap_that_is_named() {
    let (_place, at) = place();
    std::fs::create_dir_all(at.join("d")).unwrap();
    std::fs::create_dir_all(at.join("far/away")).unwrap();
    let bound = at.join("d/s");
    let _listener = UnixListener::bind(&bound).unwrap();
    std::fs::rename(at.join("d"), at.join("far/away/d")).unwrap();
    assert!(!found_for(&[&bound]).contains(&at.join("far/away/d/s")));
}

/// Finding H1, and why it stops nothing any more (`docs/SPEC.md`, "Wer
/// lauscht"). Fails if a socket with a second link somewhere else is not found
/// where it can be, or if the link nobody found is an error: any program could
/// lay one and keep every box from being made. That the second name leads
/// nowhere is the guard's to hold (`mimir_box`, `files_tests.rs`; in a real
/// box `pane_box_linked.rs`).
#[test]
fn a_second_name_nobody_found_stops_nothing() {
    let (_place, at) = place();
    std::fs::create_dir(at.join("d")).unwrap();
    std::fs::create_dir(at.join("other")).unwrap();
    let bound = at.join("d/s");
    let _listener = UnixListener::bind(&bound).unwrap();
    std::fs::hard_link(&bound, at.join("d/second")).unwrap();
    assert_eq!(found_for(&[&bound]).len(), 2, "both lie in its directory");

    let far = at.join("other/third");
    std::fs::hard_link(&bound, &far).unwrap();
    let names = found_for(&[&bound]);
    assert!(names.len() == 2 && !names.contains(&far));
    // Known, where its directory is looked through as well.
    let names = asked(&listing(&[&bound]), &[at.join("other")], LIMITS).unwrap();
    assert!(names.contains(&far));
}

/// Fails if a directory that is always looked through is not, if the search
/// goes deeper than it says, if it follows a link, or if it looks where the
/// box shows nothing.
#[test]
fn what_is_always_looked_through_is_so_without_links_and_not_where_it_is_covered() {
    let (_place, at) = place();
    for directory in ["ssh/cm/deep", "outside", "ssh/covered"] {
        std::fs::create_dir_all(at.join(directory)).unwrap();
    }
    let names = [
        "ssh/one",
        "ssh/cm/two",
        "ssh/cm/deep/three",
        "outside/four",
        "ssh/covered/five",
    ];
    let _listeners: Vec<UnixListener> = names
        .iter()
        .map(|name| UnixListener::bind(at.join(name)).unwrap())
        .collect();
    symlink(at.join("outside"), at.join("ssh/link")).unwrap();
    symlink(at.join("outside/four"), at.join("ssh/link-to-one")).unwrap();
    let covered = at.join("ssh/covered");
    let always = [at.join("ssh"), at.join("not-there")];
    let question = Question {
        always: &always,
        is_shown: &|path| !path.starts_with(&covered),
    };
    let mut names = found(&listing(&[]), &question, LIMITS).unwrap();
    names.sort();
    assert_eq!(names, [at.join("ssh/cm/two"), at.join("ssh/one")]);
}

/// Fails if a bound of the search stops a box (a program could fill a
/// directory), if the search goes on past one, or if a name the system lists
/// is lost at it.
#[test]
fn at_a_bound_the_search_ends_with_what_it_has() {
    let (_place, at) = place();
    let _listener = UnixListener::bind(at.join("s")).unwrap();
    let listed = Path::new("/home/u/listed");
    let always = [at.clone()];
    let limits = |entries: usize, patience: Duration, names: usize| Limits {
        entries,
        patience,
        names,
    };
    let minute = Duration::from_secs(60);
    let names = |limits| asked(&listing(&[listed]), &always, limits).unwrap();
    assert_eq!(
        names(limits(5, minute, 9)),
        [listed.to_owned(), at.join("s")]
    );
    assert_eq!(names(limits(0, minute, 9)), [listed]);
    assert_eq!(names(limits(5, Duration::ZERO, 9)), [listed]);
    assert_eq!(names(limits(5, minute, 1)), [listed]);
}

/// Fails if a directory of the user's own that is closed stops a box: a
/// program lays one there with one command. What lies in it is the guard's,
/// also once it is open again.
#[test]
fn a_closed_directory_is_passed_over() {
    if crate::own_user() == 0 {
        // Nothing is closed to root, and root gets no box.
        return;
    }
    let (_place, at) = place();
    let shut = at.join("ssh/shut");
    std::fs::create_dir_all(&shut).unwrap();
    let _listener = UnixListener::bind(at.join("ssh/s")).unwrap();
    let mode = |mode: u32| {
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o000);
    let names = asked(&listing(&[&shut.join("s")]), &[at.join("ssh")], LIMITS);
    mode(0o700);
    assert!(names.unwrap().contains(&at.join("ssh/s")));
}
