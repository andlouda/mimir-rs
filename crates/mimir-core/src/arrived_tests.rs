//! Whose word counts for whom (findings M1, M2 and M7 of the review of 30
//! December 2026), with real sockets and real processes. The box itself is
//! made up: this test connects and says it did so for a child of its own.

use std::process::{Child, Command, Stdio};

use tokio::net::{UnixListener, UnixSocket};

use super::*;
use crate::lineage::{ancestry, seen_in_proc, MAX_ANCESTRY};

/// A process below this one, ended with the test.
struct Below(Child);

impl Below {
    fn new() -> Self {
        let child = Command::new("sleep").arg("60").stdin(Stdio::null()).spawn();
        Self(child.expect("sleep starts"))
    }

    fn process(&self) -> ProcessId {
        ProcessId::of(self.0.id()).expect("it runs")
    }
}

impl Drop for Below {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn me() -> ProcessId {
    ProcessId::of(std::process::id()).expect("this process")
}

/// What is read of a connection this process makes with a socket of this
/// name; without one for `None`.
async fn arrived(name: Option<&[u8]>) -> Arrived {
    let place = tempfile::tempdir().expect("a directory");
    let path = place.path().join("s");
    let listener = UnixListener::bind(&path).expect("bound");
    let socket = UnixSocket::new_stream().expect("a socket");
    if let Some(name) = name {
        use std::os::unix::ffi::OsStrExt as _;
        let name = [&[0_u8][..], name].concat();
        socket
            .bind(std::ffi::OsStr::from_bytes(&name))
            .expect("named");
    }
    let (_client, taken) = tokio::join!(socket.connect(&path), listener.accept());
    let (stream, _) = taken.expect("taken");
    let peer = stream.peer_cred().expect("a peer");
    Arrived::of(&stream, &peer).expect("this process runs")
}

/// The name an outer process with this number gives a socket for a process,
/// without the kind and the byte 0 in front.
fn says(outer: u32, process: u32) -> Vec<u8> {
    let secret = (u64::from(std::process::id()) << 32) | u64::from(process);
    mimir_box::vouching_name(outer, process, secret)[3..].to_vec()
}

/// Fails if a connection without a name of ours is anybody else's than the
/// process the system names.
#[tokio::test]
async fn a_program_outside_every_box_is_itself() {
    let never = |_| async { panic!("nobody asks whether it is a box") };
    let named = format!("another-name-{}", std::process::id());
    for name in [None, Some(named.as_bytes())] {
        let arrived = arrived(name).await;
        assert_eq!(arrived.said(), Some(me()));
        assert_eq!(arrived.who(never).await, Some(me()));
    }
}

/// Findings M1 and M2. Fails if a name counts from a process that is no
/// first process of a pane with a box, whatever file it runs: a forged name
/// from outside, `LD_PRELOAD` in a `mimir` started by hand. And if the one
/// that wrote it is then taken for the client itself: it is nobody.
#[tokio::test]
async fn a_name_from_a_process_that_is_no_box_makes_its_peer_nobody() {
    let child = Below::new();
    let name = says(me().number, child.process().number);
    let arrived = arrived(Some(&name)).await;
    assert_eq!(arrived.said(), Some(child.process()));
    let asked = std::cell::Cell::new(None);
    let who = arrived.who(|process| {
        asked.set(Some(process));
        async { false }
    });
    assert_eq!(who.await, None);
    // The line of parents of a child of this very process is not read up to
    // it (`peer_lineage::lineage` ends at the core, which this test is), so
    // here the question is not even reached.
    assert_eq!(asked.get(), None);
}

/// Fails if a name that cannot be true lets its peer speak for itself: one
/// that names another outer process, a process that has ended, or that does
/// not read.
#[tokio::test]
async fn a_name_that_cannot_be_true_makes_its_peer_nobody() {
    let child = Below::new();
    let ended = {
        let gone = Below::new();
        gone.process().number
    };
    let (me, of) = (me().number, child.process().number);
    for name in [
        says(me + 1, of),
        says(1, of),
        says(me, ended),
        format!("mimir-box:{me}:{of}").into_bytes(),
        format!("mimir-box:{me}:{of}:7").into_bytes(),
        format!("mimir-box:x{me}").into_bytes(),
    ] {
        let arrived = arrived(Some(&name)).await;
        assert_eq!(arrived.said(), None);
        assert_eq!(arrived.who(|_| async { true }).await, None);
    }
}

/// The line of parents, as `who` holds it against the name. Fails if a
/// process counts that is not below the outer one, is the outer one itself,
/// or only has a number of the line.
#[test]
fn the_named_process_has_to_descend_from_the_outer_one() {
    let child = Below::new();
    let line = ancestry(child.process(), seen_in_proc).expect("a line");
    assert!(descends(&line, child.process(), me()));
    assert!(!descends(&line, me(), child.process()));
    assert!(!descends(&line, child.process(), child.process()));
    assert!(!descends(&line, child.process(), me().an_earlier_one()));
    assert!(!descends(&line, child.process().an_earlier_one(), me()));
    let other = Below::new();
    assert!(!descends(&line, child.process(), other.process()));
    assert!(!descends(&[], child.process(), me()));
}

/// Finding M1, the chain of 65 forks. Fails if a line that is longer than
/// Mimir reads proves anything: `who` makes nobody of it.
#[test]
fn a_line_of_parents_that_is_too_long_proves_nothing() {
    let last = u32::try_from(MAX_ANCESTRY).expect("a number") + 2;
    let look = |number: u32| {
        Some(crate::lineage::Seen {
            parent: number - 1,
            started: u64::from(number),
        })
    };
    let peer = ProcessId::made(last, u64::from(last));
    assert_eq!(ancestry(peer, look), None);
}

/// Every step of `who` for a name that is believed, put together by hand:
/// the core is above the box, so the line of a process in it is read whole.
/// Fails if the process that is named is not the one that comes out, or if
/// it does where the outer one is no box.
#[tokio::test]
async fn the_word_of_a_known_box_counts_for_the_process_it_names() {
    // A shell as the outer process, its child as the program: both below
    // this test, which stands in the place of the core.
    let mut outer = Command::new("/bin/sh")
        .args(["-c", "sleep 60 & echo $!; wait"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("a shell");
    let mut said = String::new();
    let mut words = std::io::BufReader::new(outer.stdout.take().expect("its words"));
    std::io::BufRead::read_line(&mut words, &mut said).expect("a number");
    let program = ProcessId::of(said.trim().parse().expect("a number")).expect("it runs");
    let shell = ProcessId::of(outer.id()).expect("it runs");
    let arrived = Arrived {
        peer: shell,
        says: Says::For(program),
    };
    let is_box = |process| async move { process == shell.number };
    assert_eq!(arrived.who(is_box).await, Some(program));
    assert_eq!(arrived.who(|_| async { false }).await, None);
    // One that does not descend from it, known or not.
    let stranger = Below::new();
    let another = Arrived {
        says: Says::For(stranger.process()),
        ..arrived
    };
    assert_eq!(another.who(|_| async { true }).await, None);
    // The box has ended: its word is nobody's.
    outer.kill().expect("ended");
    outer.wait().expect("collected");
    assert_eq!(arrived.who(|_| async { true }).await, None);
    let _ = rustix::process::kill_process(
        rustix::process::Pid::from_raw(i32::try_from(program.number).expect("a number"))
            .expect("a process"),
        rustix::process::Signal::TERM,
    );
}
