use std::os::unix::net::{UnixListener, UnixStream};

use super::*;

/// This process stands in for the `ssh` of a login: it is the one that
/// listens on the sockets made here.
fn me() -> Option<u32> {
    Some(std::process::id())
}

/// A listener as OpenSSH makes the one of a master: bound at the path, a dot
/// and 16 random characters, linked to the path, and the first name taken
/// away (`mux.c`).
fn master_at(path: &Path) -> UnixListener {
    let mut bound = path.as_os_str().to_owned();
    bound.push(".Ab3dEf6hIj9lMn2p");
    let listener = UnixListener::bind(&bound).unwrap();
    std::fs::hard_link(&bound, path).unwrap();
    std::fs::remove_file(&bound).unwrap();
    listener
}

fn login(name: &str, path: &Path, ssh: Option<u32>) -> Login {
    Login {
        name: name.to_owned(),
        carrier: 0,
        path: path.to_owned(),
        ssh,
        verdict: Arc::default(),
    }
}

async fn proved(path: &Path) -> OwnConnection {
    match look(path, me()).await {
        Found::Own(own) => own,
        Found::Nothing => panic!("nothing found"),
        Found::Not(why) => panic!("not taken for its own: {why:?}"),
    }
}

/// Whether somebody connected to this socket.
fn reached(listener: &UnixListener) -> bool {
    listener.set_nonblocking(true).unwrap();
    listener.accept().is_ok()
}

/// Takes what connected while the socket was proved.
fn drain(listener: &UnixListener) {
    while reached(listener) {}
}

/// Finding R11 of the seventh review. Fails where the process that listens
/// is not compared (`peer.pid()` in `look`).
#[tokio::test]
async fn a_socket_counts_only_if_the_ssh_of_the_login_listens_on_it() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("s");
    assert!(matches!(look(&path, me()).await, Found::Nothing));

    let _listener = master_at(&path);
    assert!(matches!(look(&path, me()).await, Found::Own(_)));
    // Another process than the one Mimir started, or one nobody knows:
    // never its own, whatever the reason is called (below).
    let other = std::process::id() + 1;
    assert!(matches!(look(&path, Some(other)).await, Found::Not(_)));
    assert!(matches!(look(&path, None).await, Found::Not(_)));

    // A link to a socket, a file, a socket nobody listens on.
    let link = place.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(matches!(look(&link, me()).await, Found::Not(_)));
    let file = place.path().join("file");
    std::fs::write(&file, "").unwrap();
    assert!(matches!(look(&file, me()).await, Found::Not(_)));
    let left = place.path().join("left");
    drop(UnixListener::bind(&left).unwrap());
    assert!(matches!(look(&left, me()).await, Found::Not(_)));
}

/// What a look says of a path, without the connection.
async fn said(path: &Path, maker: Option<u32>) -> Option<NotOwn> {
    match look(path, maker).await {
        Found::Not(why) => Some(why),
        Found::Own(_) => None,
        Found::Nothing => panic!("nothing found"),
    }
}

/// Review of the patch, S6: every login whose listener was not the started
/// process ended with "a program put it there to pass for your host", also
/// where the `ssh` on the search path is a script that starts the real one,
/// where the number of the process is not known, and where nothing answered.
/// Only what no `ssh` makes for a login says that somebody put it there.
///
/// Fails where `look` calls a case `Foreign` that can be harmless, or one
/// `Unproved` that nothing of the login can have made.
#[tokio::test]
async fn what_cannot_be_proved_is_not_called_somebody_elses() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("s");
    let _listener = master_at(&path);

    // Not known who was started; or the started process is gone.
    assert_eq!(said(&path, None).await, Some(NotOwn::Unproved));
    let mut gone = std::process::Command::new("/bin/true").spawn().unwrap();
    let ended = gone.id();
    gone.wait().unwrap();
    assert_eq!(said(&path, Some(ended)).await, Some(NotOwn::Unproved));
    // The listener descends from the started process, as the real `ssh`
    // does below a script of that name: this process below the one that
    // started the tests.
    let above = std::os::unix::process::parent_id();
    assert_eq!(said(&path, Some(above)).await, Some(NotOwn::Unproved));
    // Nobody listens.
    let left = place.path().join("left");
    drop(master_at(&left));
    assert_eq!(said(&left, me()).await, Some(NotOwn::Unproved));
    // Made for this path under a name OpenSSH is not known to bind.
    let named = place.path().join("named");
    let _direct = UnixListener::bind(&named).unwrap();
    assert_eq!(said(&named, me()).await, Some(NotOwn::Unproved));

    // Somebody else's for certain: a process that runs and that the
    // started one did not start listens (here the other way round: the
    // "ssh" is a child of the listener).
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "read -r rest"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    assert_eq!(said(&path, Some(child.id())).await, Some(NotOwn::Foreign));
    let _ = child.kill();
    let _ = child.wait();
    // A link, a file.
    let link = place.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(said(&link, me()).await, Some(NotOwn::Foreign));
    let file = place.path().join("file");
    std::fs::write(&file, "").unwrap();
    assert_eq!(said(&file, me()).await, Some(NotOwn::Foreign));
    // Made under another name and linked here (S1).
    let elsewhere = place.path().join("made-earlier");
    let _old = UnixListener::bind(&elsewhere).unwrap();
    let linked = place.path().join("linked");
    std::fs::hard_link(&elsewhere, &linked).unwrap();
    assert_eq!(said(&linked, me()).await, Some(NotOwn::Foreign));
}

/// The pane is told which of the two it was.
#[test]
fn the_verdict_of_a_login_is_kept_until_the_next_one() {
    let verdict = Verdict::default();
    assert_eq!(verdict.get(), None);
    verdict.set(NotOwn::Unproved);
    assert_eq!(verdict.get(), Some(NotOwn::Unproved));
    verdict.set(NotOwn::Foreign);
    assert_eq!(verdict.get(), Some(NotOwn::Foreign));
    verdict.clear();
    assert_eq!(verdict.get(), None);
}

/// Review of the patch, S1: the kernel names the number of the process that
/// began to listen, also long after that process is gone. A listener made
/// earlier under the number the `ssh` of a login has now, and linked to the
/// path of that login once it is known, passed for the socket of the login.
/// Here this process is both: the one that listened and the "ssh".
///
/// Fails where `look` does not ask with which name the listener was bound
/// (`bound_for`): every case here has the right process number and user.
#[tokio::test]
async fn a_listener_made_before_the_login_and_linked_to_its_path_is_anothers() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("s");

    // Made somewhere else, linked into place.
    let elsewhere = place.path().join("made-earlier");
    let _old = UnixListener::bind(&elsewhere).unwrap();
    std::fs::hard_link(&elsewhere, &path).unwrap();
    assert!(matches!(
        look(&path, me()).await,
        Found::Not(NotOwn::Foreign)
    ));
    std::fs::remove_file(&path).unwrap();

    // Bound at the path itself: `ssh` never does that.
    let _direct = UnixListener::bind(&path).unwrap();
    assert!(matches!(look(&path, me()).await, Found::Not(_)));
    std::fs::remove_file(&path).unwrap();

    // Names that are nearly the one of this login.
    for (number, end) in [
        ".Ab3dEf6hIj9lMn2",   // one short
        ".Ab3dEf6hIj9lMn2pq", // one long
        ".Ab3dEf6hIj9lMn2-",  // not a letter or digit
        "-Ab3dEf6hIj9lMn2p",  // no dot
        "x.Ab3dEf6hIj9lMn2p", // the socket of another login
    ]
    .into_iter()
    .enumerate()
    {
        let mut bound = path.as_os_str().to_owned();
        bound.push(end);
        let _near = UnixListener::bind(&bound).unwrap();
        std::fs::hard_link(&bound, &path).unwrap();
        assert!(
            matches!(look(&path, me()).await, Found::Not(_)),
            "{number}: {end}"
        );
        std::fs::remove_file(&path).unwrap();
    }

    // The one this login's `ssh` makes.
    let _master = master_at(&path);
    assert!(matches!(look(&path, me()).await, Found::Own(_)));
}

#[test]
fn only_the_name_openssh_binds_for_a_login_counts() {
    let path = Path::new("/run/user/1000/mimir-rs/ssh/0123456789abcd00deadbeef");
    let with = |end: &str| {
        let mut bound = path.as_os_str().to_owned();
        bound.push(end);
        bound_for(path, Path::new(&bound))
    };
    assert!(with(".0123456789abcdEF"));
    assert!(with(".zzzzzzzzzzzzzzzz"));
    assert!(!with(""));
    assert!(!with("."));
    assert!(!with(".0123456789abcdE"));
    assert!(!with(".0123456789abcdEFG"));
    assert!(!with(".0123456789abcd/F"));
    assert!(!with(".0123456789abcd\u{e4}"));
    assert!(!with("/0123456789abcdEF"));
    // Never a name that only ends like it.
    assert!(!bound_for(path, Path::new("/tmp/x.0123456789abcdEF")));
    assert!(!bound_for(path, Path::new("s.0123456789abcdEF")));
}

/// Finding R11: whoever exchanges the socket at its path is never reached.
/// Fails where `way` gives the path of the socket.
#[tokio::test]
async fn the_way_leads_to_the_socket_that_was_proved_whatever_stands_at_its_path() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("s");
    let master = master_at(&path);
    let own = proved(&path).await;
    assert!(own.at_its_path());
    drain(&master);

    std::fs::remove_file(&path).unwrap();
    let foreign = UnixListener::bind(&path).unwrap();
    assert!(!own.at_its_path());

    let way = own.way();
    assert!(!way.contains(path.to_str().unwrap()), "{way}");
    UnixStream::connect(&way).expect("the master is still there");
    assert!(reached(&master));
    assert!(!reached(&foreign));

    // The same way as long as its holder lives; another holder, the same
    // master, where somebody ended it.
    assert_eq!(own.way(), way);
    let holder = lock(&own.holder).as_ref().expect("a holder").0.id();
    let pid = rustix::process::Pid::from_raw(i32::try_from(holder).unwrap()).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::KILL).unwrap();
    for _ in 0..200 {
        if own.way() != way {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let again = own.way();
    assert_ne!(again, way);
    UnixStream::connect(&again).expect("the master is still there");
    assert!(reached(&master));
    assert!(!reached(&foreign));

    // With the connection its holder goes: the way leads nowhere.
    drop(own);
    assert!(UnixStream::connect(&again).is_err());
}

/// Fails where `watched` does not keep what it proved, or lets the end of
/// the login wait for it.
#[tokio::test]
async fn a_login_whose_socket_is_its_own_is_kept_until_it_is_forgotten() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("s");
    let name = path.to_str().unwrap();
    let (says, events) = mpsc::channel(4);
    let login = login(name, &path, me());
    let verdict = Arc::clone(&login.verdict);
    let mut heard = watched(events, login);

    says.send(PtyEvent::Output(b"a question".to_vec()))
        .await
        .unwrap();
    assert_eq!(
        heard.recv().await,
        Some(PtyEvent::Output(b"a question".to_vec()))
    );
    assert!(of(name, 0).is_none());
    let _master = master_at(&path);
    says.send(PtyEvent::Exited(Exit::Code(0))).await.unwrap();
    assert_eq!(heard.recv().await, Some(PtyEvent::Exited(Exit::Code(0))));
    assert_eq!(heard.recv().await, None);
    assert_eq!(verdict.get(), None);

    let own = of(name, 0).expect("kept");
    assert!(of(name, 1).is_none());
    assert_ne!(own.way(), NO_CONNECTION);
    // Only the connection that ended goes, never one made since.
    let another = Arc::new(proved(&path).await);
    forget(name, 0, &another);
    assert!(of(name, 0).is_some());
    forget(name, 0, &own);
    assert!(of(name, 0).is_none());
}

/// Finding R11: a socket somebody put at the path while the user logs in.
/// The login ends as failed and is not kept, whether it is seen while `ssh`
/// runs or as it ends well. Fails where `watched` hands the end on as it
/// is, or never looks before it.
#[tokio::test]
async fn a_login_beside_a_socket_of_another_ends_as_failed() {
    for ends in [false, true] {
        let place = tempfile::tempdir().unwrap();
        let path = place.path().join("s");
        let name = path.to_str().unwrap();
        let _another = UnixListener::bind(&path).unwrap();
        let (says, events) = mpsc::channel(4);
        let login = login(name, &path, Some(std::process::id() + 1));
        let verdict = Arc::clone(&login.verdict);
        if ends {
            says.send(PtyEvent::Exited(Exit::Code(0))).await.unwrap();
        }
        let mut heard = watched(events, login);
        let end = tokio::time::timeout(Duration::from_secs(20), heard.recv())
            .await
            .expect("the login ends by itself");
        assert_eq!(end, Some(PtyEvent::Exited(NOT_OURS)));
        assert!(verdict.get().is_some());
        assert!(of(name, 0).is_none());
        // Its terminal is let go of, and with it `ssh`.
        says.closed().await;
    }
}

/// Review of the patch, S7: a connection was kept at the first proof. If its
/// `ssh` then ended with another code or was cut, the entry stayed and the
/// next call found it.
///
/// Fails where `watched` keeps a connection before its `ssh` has ended with
/// 0, or keeps it although it ended otherwise.
#[tokio::test]
async fn a_proved_connection_counts_only_once_its_login_has_ended_well() {
    // How the login ends, and whether its connection is found afterwards.
    let ends = [
        (Some(Exit::Code(0)), true),
        (Some(Exit::Code(255)), false),
        (Some(Exit::Code(1)), false),
        (Some(Exit::Lost), false),
        // Cut: nobody says how it ended.
        (None, false),
    ];
    for (end, kept) in ends {
        let place = tempfile::tempdir().unwrap();
        let path = place.path().join("s");
        let name = path.to_str().unwrap();
        let (says, events) = mpsc::channel(4);
        let login = login(name, &path, me());
        let verdict = Arc::clone(&login.verdict);
        let mut heard = watched(events, login);
        let _master = master_at(&path);
        // Long enough to be looked at and proved while the login runs.
        tokio::time::sleep(LOOK_EVERY * 6).await;
        assert_eq!(verdict.get(), None, "{end:?}");
        assert!(of(name, 0).is_none(), "{end:?}: counted before the end");

        match end {
            Some(exit) => {
                says.send(PtyEvent::Exited(exit)).await.unwrap();
                assert_eq!(heard.recv().await, Some(PtyEvent::Exited(exit)));
            }
            None => drop(says),
        }
        assert_eq!(heard.recv().await, None);
        assert_eq!(of(name, 0).is_some(), kept, "{end:?}");
        if let Some(own) = of(name, 0) {
            forget(name, 0, &own);
        }
    }
}

/// Review of the patch, S8: a master that ended by itself left its holder,
/// the open file of its socket and its entry behind until somebody asked
/// about exactly that connection.
///
/// Fails where `sweep` leaves a connection whose socket is gone, or takes
/// one whose socket stands.
#[tokio::test]
async fn a_connection_whose_master_has_ended_is_swept_with_its_holder() {
    let place = tempfile::tempdir().unwrap();
    let (ended, stands) = (place.path().join("ended"), place.path().join("stands"));
    let (ended_name, stands_name) = (ended.to_str().unwrap(), stands.to_str().unwrap());
    let _ended_master = stand_in(ended_name, 0, &ended).await;
    let _standing_master = stand_in(stands_name, 0, &stands).await;
    let way = of(ended_name, 0).expect("kept").way();
    UnixStream::connect(&way).expect("the holder keeps the socket open");

    // Nothing has ended: nothing of these two goes.
    sweep();
    assert!(of(ended_name, 0).is_some());
    assert!(of(stands_name, 0).is_some());

    // The master takes its socket along when it ends.
    // (Another test may sweep at the same moment: only what is left counts.)
    std::fs::remove_file(&ended).unwrap();
    sweep();
    assert!(of(ended_name, 0).is_none());
    assert!(of(stands_name, 0).is_some());
    // The holder is gone with it: its way leads nowhere.
    assert!(UnixStream::connect(&way).is_err());

    // A socket that was only moved still leads to its master: it stays
    // (`tests/ssh.rs`, where a call over such a connection still arrives).
    let moved = place.path().join("moved");
    std::fs::rename(&stands, &moved).unwrap();
    sweep();
    let kept = of(stands_name, 0).expect("only moved");
    assert!(!kept.at_its_path());
    UnixStream::connect(kept.way()).expect("its master is still reached");
    drop(kept);

    // The next connection that is kept sweeps too.
    std::fs::remove_file(&moved).unwrap();
    let other = place.path().join("other");
    let _other_master = stand_in(other.to_str().unwrap(), 0, &other).await;
    assert!(of(stands_name, 0).is_none());
    let own = of(other.to_str().unwrap(), 0).expect("kept");
    forget(other.to_str().unwrap(), 0, &own);
}

/// Review of the patch, S8: with a path of its own for every login nothing
/// took away what a master that died left behind.
///
/// Fails where a socket somebody listens on is removed, or one of a
/// connection of this run, or anything that is no socket; and where a dead
/// one stays.
#[tokio::test]
async fn only_sockets_nobody_listens_on_are_taken_out_of_the_directory() {
    let place = tempfile::tempdir().unwrap();
    let at = |name: &str| place.path().join(name);
    // Left behind by a master that died, with the first name of one too.
    drop(UnixListener::bind(at("dead")).unwrap());
    drop(UnixListener::bind(at("dead.Ab3dEf6hIj9lMn2p")).unwrap());
    // The master of another Mimir of this user: it answers.
    let _alive = UnixListener::bind(at("alive")).unwrap();
    // A connection of this run.
    let own = at("own");
    let _master = stand_in(own.to_str().unwrap(), 0, &own).await;
    std::fs::write(at("file"), "").unwrap();
    std::fs::create_dir(at("directory")).unwrap();
    std::os::unix::fs::symlink(at("dead"), at("link")).unwrap();

    // Too young to be called left behind: a login may be at work.
    assert_eq!(
        clear_dead_sockets(place.path(), Duration::from_secs(3600)).await,
        0
    );
    assert!(at("dead").exists());

    assert_eq!(clear_dead_sockets(place.path(), Duration::ZERO).await, 2);
    let mut left: Vec<String> = std::fs::read_dir(place.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["alive", "directory", "file", "link", "own"]);
    // Asked once for a directory in one run.
    drop(UnixListener::bind(at("dead")).unwrap());
    clear_left_behind(place.path()).await;
    assert!(
        at("dead").exists(),
        "younger than what counts as left behind"
    );
    let connection = of(own.to_str().unwrap(), 0).expect("kept");
    forget(own.to_str().unwrap(), 0, &connection);
}
