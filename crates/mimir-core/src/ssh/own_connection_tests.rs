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
        foreign: Arc::default(),
    }
}

async fn proved(path: &Path) -> OwnConnection {
    match look(path, me()).await {
        Found::Own(own) => own,
        Found::Nothing => panic!("nothing found"),
        Found::Foreign => panic!("found to be another's"),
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
    // Another process than the one Mimir started, or one nobody knows.
    let other = std::process::id() + 1;
    assert!(matches!(look(&path, Some(other)).await, Found::Foreign));
    assert!(matches!(look(&path, None).await, Found::Foreign));

    // A link to a socket, a file, a socket nobody listens on.
    let link = place.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(matches!(look(&link, me()).await, Found::Foreign));
    let file = place.path().join("file");
    std::fs::write(&file, "").unwrap();
    assert!(matches!(look(&file, me()).await, Found::Foreign));
    let left = place.path().join("left");
    drop(UnixListener::bind(&left).unwrap());
    assert!(matches!(look(&left, me()).await, Found::Foreign));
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
    assert!(matches!(look(&path, me()).await, Found::Foreign));
    std::fs::remove_file(&path).unwrap();

    // Bound at the path itself: `ssh` never does that.
    let _direct = UnixListener::bind(&path).unwrap();
    assert!(matches!(look(&path, me()).await, Found::Foreign));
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
            matches!(look(&path, me()).await, Found::Foreign),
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
    let foreign = Arc::clone(&login.foreign);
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
    assert!(!foreign.load(Ordering::SeqCst));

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
        let foreign = Arc::clone(&login.foreign);
        if ends {
            says.send(PtyEvent::Exited(Exit::Code(0))).await.unwrap();
        }
        let mut heard = watched(events, login);
        let end = tokio::time::timeout(Duration::from_secs(20), heard.recv())
            .await
            .expect("the login ends by itself");
        assert_eq!(end, Some(PtyEvent::Exited(NOT_OURS)));
        assert!(foreign.load(Ordering::SeqCst));
        assert!(of(name, 0).is_none());
        // Its terminal is let go of, and with it `ssh`.
        says.closed().await;
    }
}
