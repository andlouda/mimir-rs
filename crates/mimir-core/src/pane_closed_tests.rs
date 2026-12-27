//! What a pane closes to clients when its isolation is lifted, and what a
//! pane says that begins closed (`docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", findings I1 and I8 of the audit of the
//! isolation). Nothing here waits for a time: the output is handed to the
//! pane directly, in the order it would arrive.

use super::*;
use crate::pty::PtyCommand;

const SIZE: PtySize = PtySize {
    columns: 80,
    rows: 24,
};

fn terminal() -> Terminal {
    let options = mimir_term::TerminalOptions {
        scrollback: 100,
        clipboard_write: false,
    };
    Terminal::with_options(80, 24, options)
}

/// A pane without its task, with a program that says nothing by itself.
fn pane() -> Pane {
    let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
    let (pty, _events) = Pty::spawn(program, SIZE).unwrap();
    Pane {
        id: PaneId(1),
        terminal: terminal(),
        in_session: Arc::new(AtomicBool::new(false)),
        backend: Some(Backend::Pty(pty)),
        outbox: VecDeque::new(),
        exit_reported: false,
        clipboard_write: false,
        to_close: Arc::new(AtomicBool::new(false)),
        session_killed: Arc::new(AtomicBool::new(false)),
        close_tail: 0,
        closes_on_entering: None,
        input: InputLatch::default(),
        answers: Vec::new(),
        answers_since: None,
    }
}

/// What a client reads of everything the pane holds.
fn read_by_a_client(pane: &Pane) -> String {
    reading::read(&pane.terminal, ReadScope::All, None, None).text
}

/// The events of the pane so far, each as one letter: `o` for output, `c`
/// for "closed to clients", `-` for any other.
fn events(pane: &Pane) -> String {
    pane.outbox
        .iter()
        .map(|event| match event {
            Event::Output { .. } => 'o',
            Event::PaneClosedToClients { .. } => 'c',
            _ => '-',
        })
        .collect()
}

/// What a second copy of the terminal (the window's) may read after it
/// took everything the pane sent on, in its order: output is fed, a mark is
/// applied, and the core's word that the pane is closed closes. The same as the pane's own.
fn open_in_a_copy(pane: &Pane) -> Option<u64> {
    let mut copy = terminal();
    for event in &pane.outbox {
        match event {
            Event::Output { bytes, .. } => {
                let _ = copy.feed(bytes);
            }
            Event::Mark { mark, .. } => {
                let _ = copy.mark(*mark);
            }
            Event::PaneClosedToClients { .. } => copy.close_to_clients(),
            _ => {}
        }
    }
    copy.open_to_clients()
}

/// Finding I8: output the program wrote before the user lifted the
/// isolation, and Mimir had not read yet, landed behind the mark and was
/// open. Fails if the pane closes without taking what waits first (take
/// `take_what_waits` out of `Pane::command`, the way `Pane::run` takes a
/// command), if the pieces that arrive right after are not closed as well
/// (`close_tail` left at 0 in `Pane::handle`), or if a copy of the
/// terminal that takes the events in their order is not closed at the
/// same places (an event left out, or put in front of its piece). No
/// piece of output carries a mark: what closes is the core's own word.
#[tokio::test]
async fn output_on_its_way_when_an_isolation_is_lifted_is_closed_with_the_rest() {
    let mut pane = pane();
    let (program, mut waiting) = mpsc::channel(8);
    pane.output(b"shown while isolated\r\n".to_vec(), &mut waiting);
    // In the queue of the pane when the lifting comes.
    program
        .try_send(PtyEvent::Output(b"waiting in the queue\r\n".to_vec()))
        .unwrap();

    // The lifting, as `Pane::run` takes it: the client has no room for
    // more events just then, and the pane takes what waits all the same.
    while pane.outbox.len() < OUTBOX_LIMIT {
        pane.outbox.push_back(Event::Bell { pane: pane.id });
    }
    pane.to_close.store(true, Ordering::SeqCst);
    let (reply, _) = oneshot::channel();
    pane.command(Command::CloseToClients { reply }, &mut waiting);
    assert_eq!(read_by_a_client(&pane).trim(), "");
    assert_eq!(open_in_a_copy(&pane), pane.terminal.open_to_clients());

    // Still in the pipe then: the next two pieces that arrive.
    pane.output(b"in the pipe, one\r\n".to_vec(), &mut waiting);
    pane.output(b"in the pipe, two\r\n".to_vec(), &mut waiting);
    assert_eq!(read_by_a_client(&pane).trim(), "");
    // And what comes after that is new.
    pane.output(b"written after the lifting\r\n".to_vec(), &mut waiting);

    assert_eq!(read_by_a_client(&pane).trim(), "written after the lifting");
    // A copy of the terminal closes at the same three places of the
    // stream, each right behind its piece. The window is told why.
    assert_eq!(open_in_a_copy(&pane), pane.terminal.open_to_clients());
    assert_eq!(events(&pane).replace('-', ""), "oocococo");
    for event in &pane.outbox {
        if let Event::Output { bytes, .. } = event {
            assert!(
                !bytes.windows(7).any(|part| part == b"]mimir;"),
                "a mark in bytes"
            );
        }
    }
    let whys: Vec<ClosedWhy> = pane
        .outbox
        .iter()
        .filter_map(|event| match event {
            Event::PaneClosedToClients { why, .. } => Some(*why),
            _ => None,
        })
        .collect();
    assert_eq!(whys, [ClosedWhy::Lifted, ClosedWhy::Tail, ClosedWhy::Tail]);
}

/// Output a program held back in an open synchronized update is of the
/// isolated time too, and landed behind the mark when the update ended.
/// Fails if `Pane::close_to_clients` does not end the update first.
#[tokio::test]
async fn an_update_left_open_at_the_lifting_is_closed_with_the_rest() {
    let mut pane = pane();
    let (_program, mut waiting) = mpsc::channel(8);
    pane.output(b"\x1b[?2026hheld back\r\n".to_vec(), &mut waiting);
    assert!(pane.terminal.sync_deadline().is_some());

    pane.to_close.store(true, Ordering::SeqCst);
    let (reply, _) = oneshot::channel();
    pane.command(Command::CloseToClients { reply }, &mut waiting);

    assert!(pane.terminal.sync_deadline().is_none());
    assert_eq!(read_by_a_client(&pane).trim(), "");
    assert_eq!(open_in_a_copy(&pane), pane.terminal.open_to_clients());
}

/// Finding M2 of the review of 27 December 2026: a piece that was on its way
/// at the lifting opens an update, and the update ends in a piece that is not
/// closed any more. Fails if the tail closes the terminal without ending the
/// update (`Pane::fed` calling `terminal.close_to_clients()` itself).
#[tokio::test]
async fn an_update_opened_by_the_last_closed_piece_never_lands_open() {
    for closed_piece in [1, 2] {
        let mut pane = pane();
        let (_program, mut waiting) = mpsc::channel(8);
        pane.to_close.store(true, Ordering::SeqCst);
        let (reply, _) = oneshot::channel();
        pane.command(Command::CloseToClients { reply }, &mut waiting);
        for piece in 1..=2 {
            let bytes: &[u8] = if piece == closed_piece {
                b"\x1b[?2026hof the isolated time\r\n"
            } else {
                b"in the pipe\r\n"
            };
            pane.output(bytes.to_vec(), &mut waiting);
        }
        pane.output(b"\x1b[?2026l".to_vec(), &mut waiting);
        pane.output(b"new\r\n".to_vec(), &mut waiting);

        assert_eq!(read_by_a_client(&pane).trim(), "new", "{closed_piece}");
        assert_eq!(open_in_a_copy(&pane), pane.terminal.open_to_clients());
    }
}

/// Finding I1: a pane whose terminal begins closed (it enters a session in
/// which a pane ran isolated) tells the window right behind its own first
/// word, before any output. Fails if `start` does not look at the
/// terminal it is given.
#[tokio::test]
async fn a_pane_that_begins_closed_says_so_before_any_output() {
    let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
    let (pty, pty_events) = Pty::spawn(program, SIZE).unwrap();
    let mut closed = terminal();
    closed.close_to_clients();
    let (events, mut told) = mpsc::channel(1);
    let pane = PaneId(9);
    let begins = Begins {
        isolated: false,
        closed: Some(ClosedWhy::Entered),
    };
    let _handle = start(
        pane,
        closed,
        Backend::Pty(pty),
        pty_events,
        events,
        false,
        begins,
    );

    assert!(matches!(
        told.recv().await,
        Some(Event::PaneOpened { pane: opened, .. }) if opened == pane
    ));
    let why = ClosedWhy::Entered;
    assert_eq!(
        told.recv().await,
        Some(Event::PaneClosedToClients { pane, why })
    );
}

/// A terminal that begins closed keeps the picture tmux rebuilds in it
/// from clients, and gives them what the program writes afterwards: the
/// way a pane comes back into a session in which a pane ran isolated.
/// Fails if a terminal closed before it held anything forgets that at the
/// end of the picture (`Terminal::close_to_clients` on an empty terminal
/// leaving `closed` unset).
#[tokio::test]
async fn a_terminal_that_begins_closed_closes_the_picture_tmux_hands_back() {
    let mut pane = pane();
    pane.terminal.close_to_clients();
    let (_program, mut waiting) = mpsc::channel(8);
    let mut picture = mimir_term::PICTURE_BEGINS.to_vec();
    picture.extend_from_slice(b"typed while isolated\r\nand its answer\r\n$ ");
    picture.extend_from_slice(mimir_term::PICTURE_ENDS);

    pane.output(picture, &mut waiting);
    assert_eq!(read_by_a_client(&pane).trim(), "");

    pane.output(b"ls\r\nnew output\r\n".to_vec(), &mut waiting);
    let read = read_by_a_client(&pane);
    assert!(
        !read.contains("typed while isolated"),
        "the picture is open"
    );
    assert!(!read.contains("and its answer"), "the picture is open");
    assert!(read.contains("new output"));
}

/// Finding IK-2 of the review, for a host: the pane closed only if the
/// host said that the session was there before, and that answer is empty
/// when the host could not be asked. Fails if `Pane::kept` looks at
/// `resumed` again.
#[tokio::test]
async fn a_pane_on_a_host_closes_when_it_is_in_its_session_whatever_the_host_said() {
    let mut pane = pane();
    pane.closes_on_entering = Some(ClosedWhy::Entered);
    let (_program, mut waiting) = mpsc::channel(8);
    pane.output(b"what the login said\r\n".to_vec(), &mut waiting);

    // The host could not be asked: "not there before", though it was.
    pane.kept(Some(Kept {
        session: "mimir-01234567-0123456789ab".to_owned(),
        resumed: false,
    }));
    let mut picture = mimir_term::PICTURE_BEGINS.to_vec();
    picture.extend_from_slice(b"typed while isolated\r\n$ ");
    picture.extend_from_slice(mimir_term::PICTURE_ENDS);
    pane.output(picture, &mut waiting);
    pane.output(b"ls\r\nnew output\r\n".to_vec(), &mut waiting);

    let read = read_by_a_client(&pane);
    assert!(
        !read.contains("typed while isolated"),
        "the picture is open"
    );
    assert!(read.contains("new output"));
    assert_eq!(open_in_a_copy(&pane), pane.terminal.open_to_clients());
    // A pane that is in no session closes nothing.
    let mut plain = self::pane();
    plain.closes_on_entering = Some(ClosedWhy::Entered);
    plain.kept(None);
    assert!(!plain.terminal.was_closed_to_clients());
}
