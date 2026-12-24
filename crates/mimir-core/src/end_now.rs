//! Ends the program at once, whatever it is in the middle of.

use std::time::Duration;

/// The exit code of a program that was ended by the user's second signal:
/// 128 and the number of SIGINT, as a shell says it.
const ENDED: i32 = 130;
/// How long the ordinary way out may take.
const WAY_OUT: Duration = Duration::from_millis(500);

/// Ends this process now, without waiting for anything it holds. The system
/// closes its terminals and pipes: a program in a terminal of Mimir's gets
/// its hangup, a session in tmux goes on without its client.
///
/// The ordinary way out runs what libraries left to be done at the end, and
/// one of them could wait for a thread that is stuck; after a moment the
/// system ends the process without asking.
pub fn end_now() -> ! {
    std::thread::spawn(|| {
        std::thread::sleep(WAY_OUT);
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL);
    });
    std::process::exit(ENDED)
}
