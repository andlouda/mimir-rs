//! The program that says the key: what the system names is held against the
//! one the user pinned the client to.
//!
//! The real `mimir mcp` protects its memory, and the system hides its program
//! from every other process. No process here does that: the test with the
//! built program is `mimir-ui/tests/pinned_adapter.rs`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use super::*;

/// A process that runs `program` for a while, until it is dropped.
struct Running(Child);

impl Running {
    fn of(program: &Path) -> Self {
        // A test beside this one that starts a program at the moment a copy
        // is written holds that file open for an instant.
        for _ in 0..200 {
            let started = Command::new(program)
                .arg("600")
                .stdin(Stdio::null())
                .spawn();
            match started {
                Ok(child) => return Self(child).runs(program),
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(error) => panic!("{program:?}: {error}"),
            }
        }
        panic!("{program:?} stays busy");
    }

    /// Waits until the system names the program: it goes on here before the new
    /// process is its own program to others, and one that cannot be read is
    /// taken for the hardened adapter. No client connects that early.
    fn runs(self, program: &Path) -> Self {
        let program = program.canonicalize().unwrap();
        let link = format!("/proc/{}/exe", self.0.id());
        for _ in 0..500 {
            if std::fs::read_link(&link).is_ok_and(|now| now == program) {
                return self;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("{program:?} does not run");
    }

    fn peer(&self) -> Peer {
        Peer::of_number(self.0.id()).expect("it runs")
    }

    fn program(&self) -> String {
        let link = format!("/proc/{}/exe", self.0.id());
        let program = std::fs::read_link(link).unwrap();
        program.to_str().unwrap().to_owned()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A program of the test's own that can be replaced: a copy of `sleep`.
fn agent(place: &tempfile::TempDir) -> PathBuf {
    let path = place.path().canonicalize().unwrap().join("agent");
    std::fs::copy("/bin/sleep", &path).unwrap();
    path
}

/// Fails if a pinned client is let in from another program or from one that
/// cannot be proven, or if the log does not tell that from a wrong key.
#[tokio::test]
async fn a_pinned_client_is_let_in_from_its_program_alone() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let key = made.key.for_hello();
    let place = tempfile::tempdir().unwrap();
    let running = Running::of(&agent(&place));
    let gate = &setup.gate;
    assert!(
        !gate.pin_client(gate.clicked(), &made.id, "/bin/sleep"),
        "nobody spoke yet"
    );
    let spoke = running.peer();
    let first = setup.hello_of(1, Some(&key), Some(&spoke), "x").await;
    first.expect("not pinned yet");
    let program = running.program();
    assert_eq!(gate.ai_clients()[0].spoke, Some(program.clone()));
    // Another connection of the same client, from who knows where.
    setup.enters(2, &made).await;
    // Somebody else used the key after the page named a program (finding N8).
    assert!(!gate.pin_client(gate.clicked(), &made.id, "/bin/sleep"));
    assert!(gate.pin_client(gate.clicked(), &made.id, &program));

    assert_eq!(setup.last().tool, "ai_client_pinned");
    assert_eq!(gate.ai_clients()[0].program, Some(program.clone()));
    assert_eq!(setup.code_of(1, Tool::ListPanes {}).await, None);
    assert_eq!(
        setup.code_of(2, Tool::ListPanes {}).await,
        Some(RefusalCode::Key),
        "it is not proven to be that program"
    );
    let again = setup.hello_of(3, Some(&key), Some(&spoke), "x").await;
    assert!(again.is_ok());
    // The program this test runs as is another one, `sleep` at its own path
    // is too, and one that has ended is none.
    let original = Running::of(Path::new("/bin/sleep"));
    let mut ended = Running::of(&place.path().join("agent"));
    let gone = ended.peer();
    let _ = ended.0.kill();
    let _ = ended.0.wait();
    let (me, other) = (Peer::of_number(std::process::id()), original.peer());
    let mut said = Vec::new();
    for peer in [me.as_ref(), Some(&other), Some(&gone), None] {
        let answer = setup.hello_of(4, Some(&key), peer, "x").await.unwrap_err();
        assert_eq!(code(&answer), Some(RefusalCode::Key));
        let entry = setup.last();
        assert_eq!(entry.tool, "hello_wrong_program");
        assert_eq!(entry.client, "laptop");
        said.push(answer);
    }
    // To the one who knocks it reads like a wrong key.
    said.push(setup.hello(5, Some(&other_key())).await.unwrap_err());
    assert!(said.windows(2).all(|pair| pair[0] == pair[1]));

    // It is pinned once, and letting go needs its ticket.
    assert!(!gate.pin_client(gate.clicked(), &made.id, &program));
    let unpin = || UserChange::ClientUnpinned(made.id.clone());
    assert!(!setup.does(unpin()));
    assert_eq!(gate.ai_clients()[0].program, Some(program));
    let what = Widening::ClientUnpinned {
        client: made.id.clone(),
    };
    setup.confirmed(1, what);
    let begun = gate
        .begin_ticketed(unpin(), gate.clicked())
        .expect("confirmed");
    assert!(gate.finish(begun));
    assert!(!gate.widens(&unpin()));
    setup.enters(6, &made).await;
}

/// Finding M4 (c): only the path was compared. Fails if another file at the
/// same path is taken for the pinned one, or if the same file with another
/// content is.
#[tokio::test]
async fn another_file_or_another_content_at_the_same_path_is_another_program() {
    use std::io::Write as _;
    for replaced in [true, false] {
        let setup = setup();
        let made = setup.makes("laptop", Level::Read);
        let key = made.key.for_hello();
        let place = tempfile::tempdir().unwrap();
        let path = agent(&place);
        {
            let running = Running::of(&path);
            let peer = running.peer();
            let first = setup.hello_of(1, Some(&key), Some(&peer), "x").await;
            first.unwrap();
            let shown = path.to_str().unwrap();
            let clicked = setup.gate.clicked();
            assert!(setup.gate.pin_client(clicked, &made.id, shown));
        }
        if replaced {
            // The old one stays, so that its number is not given again.
            std::fs::rename(&path, place.path().join("old")).unwrap();
            std::fs::copy("/bin/sleep", &path).unwrap();
        } else {
            // Bytes behind the end of a program change nothing it does.
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            file.write_all(b"x").unwrap();
        }
        let running = Running::of(&path);
        let peer = running.peer();
        // Finding L2: also behind a flood of others it has its own line.
        for _ in 0..REFUSED_HELLOS.at_once * 2 {
            let _ = setup.hello(9, None).await;
        }
        let answer = setup.hello_of(2, Some(&key), Some(&peer), "x").await;
        assert_eq!(refused(&answer), Some(RefusalCode::Key), "{replaced}");
        assert_eq!(setup.last().tool, "hello_wrong_program");
    }
}

/// `mimir mcp` is this very program where it can be read: what counts is who
/// started it. Here this test program stands for it.
#[tokio::test]
async fn for_mimirs_own_adapter_the_program_that_started_it_counts() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let me = Peer::of_number(std::process::id()).unwrap();
    let key = made.key.for_hello();
    let answer = setup.hello_of(1, Some(&key), Some(&me), "x").await;
    answer.unwrap();
    let own = std::env::current_exe().unwrap();
    let spoke = setup.gate.ai_clients()[0].spoke.clone();
    let above = std::os::unix::process::parent_id();
    let above = std::fs::read_link(format!("/proc/{above}/exe")).unwrap();
    assert_eq!(spoke.as_deref(), above.to_str());
    assert_ne!(spoke.as_deref(), own.to_str());
}

/// Finding N5: a lower level waits beside the vault because its seal could not
/// be made, and somebody put the old entry back. Fails if pinning the client,
/// which asks for no ticket, lifts that level.
#[tokio::test]
async fn a_pin_lifts_no_level() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let place = tempfile::tempdir().unwrap();
    let running = Running::of(&agent(&place));
    let peer = running.peer();
    let key = made.key.for_hello();
    let answer = setup.hello_of(1, Some(&key), Some(&peer), "x").await;
    answer.unwrap();
    let old = setup.on_disk(&made.id);
    setup.place.set_refuse_writes(true);
    assert!(!setup.does(UserChange::ClientLevel {
        client: made.id.clone(),
        highest: Level::Read,
    }));
    setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
    setup.place.set_refuse_writes(false);
    let clicked = setup.gate.clicked();
    assert!(setup.gate.pin_client(clicked, &made.id, &running.program()));
    let call = Tool::MinimizePane { pane: 1 };
    assert_eq!(setup.code_of(1, call).await, Some(RefusalCode::Level));
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);
}

/// Block K1b, at a pin: the user clicks "pin" in one window, and before that is
/// written they lower the client in another one, or remove it. Fails if the pin
/// writes the entry as it was over it.
#[tokio::test]
async fn a_pin_never_writes_over_a_later_no_of_another_window() {
    let place = tempfile::tempdir().unwrap();
    let running = Running::of(&agent(&place));
    let peer = running.peer();
    for locked in [false, true] {
        for removes in [false, true] {
            let case = format!("locked {locked}, removes {removes}");
            let setup = setup();
            let made = setup.makes("laptop", Level::Run);
            let key = made.key.for_hello();
            let answer = setup.hello_of(1, Some(&key), Some(&peer), "x").await;
            answer.unwrap();
            let (vault, other) = super::kept::another_window(&setup);
            assert_eq!(other.ai_clients().len(), 1, "{case}");
            let clicked = setup.gate.clicked();

            if locked {
                vault.lock();
            }
            let no = if removes {
                UserChange::ClientRemoved(made.id.clone())
            } else {
                UserChange::ClientLevel {
                    client: made.id.clone(),
                    highest: Level::Read,
                }
            };
            let _ = other.finish(other.begin(no));

            let program = running.program();
            let gate = &setup.gate;
            assert!(!gate.pin_client(clicked, &made.id, &program), "{case}");
            gate.settle_seals();
            if removes {
                let answer = setup.hello_of(2, Some(&key), Some(&peer), "x").await;
                assert_eq!(refused(&answer), Some(RefusalCode::Key), "{case}");
            } else {
                let listed = gate.ai_clients();
                assert_eq!(listed[0].highest, Level::Read, "{case}");
                assert_eq!(listed[0].program, None, "{case}");
                // Clicked with that known, it is pinned, at the lower level.
                assert!(gate.pin_client(gate.clicked(), &made.id, &program));
                assert_eq!(gate.ai_clients()[0].highest, Level::Read, "{case}");
            }
        }
    }
}

/// A shell says nothing about the agent it started. Fails if a client can be
/// pinned to one.
#[tokio::test]
async fn a_client_is_never_pinned_to_a_shell() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let place = tempfile::tempdir().unwrap();
    let shell = place.path().canonicalize().unwrap().join("bash");
    std::fs::copy("/bin/sleep", &shell).unwrap();
    let running = Running::of(&shell);
    let peer = running.peer();
    let key = made.key.for_hello();
    let answer = setup.hello_of(1, Some(&key), Some(&peer), "x").await;
    answer.unwrap();
    let shown = setup.gate.ai_clients()[0].spoke.clone().unwrap();
    let clicked = setup.gate.clicked();
    assert!(!setup.gate.pin_client(clicked, &made.id, &shown));
}
