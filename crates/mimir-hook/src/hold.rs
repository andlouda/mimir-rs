//! A call that is held: in a pane of Mimir the checking hook never has
//! Claude Code ask in the terminal (`docs/SPEC.md`, "Mimir fragt im eigenen
//! Fenster: halten statt fragen").
//!
//! Where the last word of a check would be a question, and the entry of the
//! hook is one that holds ([`pane`]), the question goes to the Mimir of the
//! pane, which puts it to its user in its own window, and this program waits
//! for the one line that comes back. A yes is the one "allow" this program
//! says, for the call of this run and no other
//! ([`mimir_judge::call::held_allow`]); everything else is a denial: a no, no
//! answer in time, nobody at the socket, an answer that is none, a listener
//! that cannot be the Mimir of the pane. Never a silent yes.
//!
//! - **Only an entry that holds, and only in a pane.** The shell around the
//!   checker says that the entry holds, in a variable it sets itself
//!   ([`mimir_judge::call::HOLD_VARIABLE`]; it starts the checker with an
//!   empty environment). A pane is where both of Mimir's variables are. Any
//!   other run asks as before: there is no window of Mimir for that terminal,
//!   and no AI client of Mimir types there.
//! - **The connection stays open, and says nothing more.** This program does
//!   not close its end after the line: an end of the connection tells the
//!   core that the hook is gone (the user ended the wait in Claude Code), and
//!   the question leaves the window.
//! - **A Mimir that is away for a moment is waited for** ([`Times::unreached`]):
//!   nobody takes the connection, or it ends without an answer. Tried again
//!   every second for that long, counted anew after each connection that was
//!   made, and never beyond the whole patience.
//! - **Nothing is held for a listener that is not proven** to be the Mimir
//!   above this program ([`super::answerer::proven_above`]): then the hook
//!   asks as before there was holding. A yes counts from that very process
//!   alone. A no needs no proof.
//! - **The checker ends with its hook** ([`is_abandoned`]): once nobody
//!   reads its output any more it lets go of the question.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mimir_judge::call::{
    kept_for_the_user, Call, Held, HoldWords, Verdict, HOLD_MARGIN_SECONDS, HOLD_PATIENCE_SECONDS,
    HOLD_UNREACHED_SECONDS, HOLD_VALUE, HOLD_VARIABLE,
};

/// The most bytes of an answer that are read.
const MAX_ANSWER: usize = 64;
/// How long between two tries to reach the Mimir of the pane.
const PAUSE: Duration = Duration::from_secs(1);
/// How long the Mimir of the pane may take to take the line.
const WRITE_PATIENCE: Duration = Duration::from_secs(2);

/// How long a held call waits.
pub(super) struct Times {
    /// For the answer, from the first try on.
    pub(super) patience: Duration,
    /// For a Mimir that does not take the connection, or ended one without
    /// an answer.
    pub(super) unreached: Duration,
}

impl Times {
    /// The times of a held call, or these where a test names others.
    pub(super) fn or(patience: Option<Duration>, unreached: Option<Duration>) -> Self {
        let usual = Self::default();
        Self {
            patience: patience.unwrap_or(usual.patience),
            unreached: unreached.unwrap_or(usual.unreached),
        }
    }
}

/// A question the hook would have Claude Code ask, in a pane of Mimir.
pub(super) struct Asked<'a> {
    pub(super) mark: &'a str,
    /// The socket of the Mimir of the pane.
    pub(super) named: &'a Path,
    /// The call as it is judged, the mode of its agent, and the names of
    /// its fields nobody sees; `None` where the call was never read whole.
    pub(super) wanted: Option<(&'a Call, Option<&'static str>, &'a [String])>,
    pub(super) verdict: &'a Verdict,
    /// What Claude Code calls the call.
    pub(super) id: Option<&'a str>,
}

impl Asked<'_> {
    /// The line for the Mimir of the pane; `asks`: the hook holds nothing
    /// and asks in the terminal. With the hook's own word on whether the
    /// question is kept for the user: it alone knows the path of its own
    /// program (finding M4 of the review of `w-ask`).
    fn line(&self, asks: bool) -> Result<Vec<u8>, &'static str> {
        let (call, mode, more) = self.wanted.ok_or("check_failed")?;
        let words = HoldWords {
            kept: kept_for_the_user(call, &[], self.verdict),
            asks,
        };
        call.hold_line_with(self.mark, mode, self.verdict.rule, self.id, more, words)
            .ok_or("too_long")
    }

    /// Has the question held by the Mimir that is proven to be above this
    /// program (`proven`, [`super::answerer::proven_above`]) and waits for
    /// its answer. Where nobody is proven nothing is held: the Mimir of the
    /// pane is told which call Claude Code is about to ask about
    /// ([`note`]), and `None` says that the question goes to Claude Code as
    /// it did before there was holding. A call that was never read whole,
    /// or is too large for a line, cannot be put to anybody: held, that is
    /// a no.
    pub(super) fn held_or_noted(
        &self,
        proven: Option<super::answerer::Process>,
        times: &Times,
    ) -> Option<Held> {
        let Some(proven) = proven else {
            match self.line(true) {
                Ok(line) => note(self.named, &line),
                Err(_) => drop(super::check::UNTOLD.set(())),
            }
            return None;
        };
        Some(match self.line(false) {
            Ok(line) => put(self.named, &line, proven, times),
            Err(why) => Held::No(why),
        })
    }
}

/// How long the Mimir of the pane may take to note a call that is not held.
const NOTE_PATIENCE: Duration = Duration::from_millis(500);

/// Tells the Mimir of the pane of a call this program does not hold and has
/// Claude Code ask about (`docs/SPEC.md`, "Wer am Socket antwortet", point
/// 4): one line, and whatever comes back is read and means nothing. A Mimir
/// that is not there, or does not know such a line, knows nothing of the
/// call, and then only its user answers the question.
fn note(named: &Path, line: &[u8]) {
    let Some(mut stream) = super::check::reach_at_once(named) else {
        return;
    };
    if stream.set_write_timeout(Some(NOTE_PATIENCE)).is_err()
        || stream.set_read_timeout(Some(NOTE_PATIENCE)).is_err()
        || stream.write_all(line).is_err()
    {
        return;
    }
    // Until the core has taken it: the question comes after this.
    let mut answer = [0_u8; MAX_ANSWER];
    let _ = stream.read(&mut answer);
}

impl Default for Times {
    fn default() -> Self {
        Self {
            patience: Duration::from_secs(HOLD_PATIENCE_SECONDS + HOLD_MARGIN_SECONDS),
            unreached: Duration::from_secs(HOLD_UNREACHED_SECONDS),
        }
    }
}

/// The mark of the pane and the socket of its Mimir, if the entry of this
/// hook holds and the hook runs in a pane of Mimir. An emptied socket
/// variable is a socket nobody listens at, not a missing variable.
pub(super) fn pane() -> Option<(String, PathBuf)> {
    if std::env::var(HOLD_VARIABLE).ok().as_deref() != Some(HOLD_VALUE) {
        return None;
    }
    let mark = std::env::var(super::MARK_VARIABLE)
        .ok()
        .filter(|mark| super::is_mark(mark))?;
    let named = std::env::var_os(super::SOCKET_VARIABLE).map(PathBuf::from)?;
    Some((mark, named))
}

/// What came of one connection.
enum Said {
    /// One of the two fixed lines.
    Answer(Held),
    /// Something else: the answer to a check of a core that does not hold
    /// yet, or nothing that is a line.
    Other,
    /// Nothing until the patience was over.
    Late,
    /// The connection ended without a word, or could not be used.
    Gone,
    /// Nobody reads the output of this program any more.
    Abandoned,
}

/// Whether nobody reads the standard output of this program any more: the
/// shell around the checker reads it through a pipe, and a pipe whose other
/// end is closed says so (finding M6 of the review of `w-ask`: `timeout`
/// puts the checker into a process group of its own, so that whoever ends
/// the shell does not end the checker, and its question stood on in the
/// window for minutes). Then this program ends, its connection with it, and
/// the core takes the question away.
///
/// To probe: that Claude Code, ending a hook, ends the shell in a way that
/// closes that end.
fn is_abandoned() -> bool {
    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    let out = std::io::stdout();
    let mut looked = [PollFd::new(&out, PollFlags::empty())];
    let at_once = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    match poll(&mut looked, Some(&at_once)) {
        Ok(_) => looked[0]
            .revents()
            .intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL),
        Err(_) => false,
    }
}

/// Puts the question in `line` ([`mimir_judge::call::Call::hold_line`]) to
/// the Mimir at `named` and waits for its answer. `proven`: the process that
/// was proven to be the Mimir above this program
/// ([`super::answerer::proven_above`]); a yes counts only from that very
/// process, as the kernel names it for the connection the answer comes over.
pub(super) fn put(
    named: &Path,
    line: &[u8],
    proven: super::answerer::Process,
    times: &Times,
) -> Held {
    let end = Instant::now() + times.patience;
    let mut tries_until = (Instant::now() + times.unreached).min(end);
    loop {
        if let Some(stream) = super::check::reach_at_once(named) {
            // Who listens is kept of the very connection the answer comes
            // over.
            let listener = super::answerer::listener_of(&stream);
            match asked(stream, line, end) {
                Said::Answer(Held::Yes) => {
                    return if listener == Some(proven) {
                        Held::Yes
                    } else {
                        Held::No("unproven")
                    };
                }
                // Nobody reads what this program says any more: Claude Code
                // ended the hook. It ends with it.
                Said::Abandoned => return Held::No("gone"),
                Said::Answer(no) => return no,
                Said::Other => return Held::No("mimir_unreadable"),
                Said::Late => return Held::No("time"),
                // It was there a moment ago: it may be starting anew.
                Said::Gone => tries_until = (Instant::now() + times.unreached).min(end),
            }
        }
        let now = Instant::now();
        if now >= tries_until {
            return Held::No("mimir_unreachable");
        }
        std::thread::sleep(PAUSE.min(tries_until.saturating_duration_since(now)));
    }
}

/// Sends the line over one connection and reads the one line that comes
/// back, until `end`.
fn asked(mut stream: UnixStream, line: &[u8], end: Instant) -> Said {
    if stream.set_write_timeout(Some(WRITE_PATIENCE)).is_err() || stream.write_all(line).is_err() {
        return Said::Gone;
    }
    let mut answer = Vec::new();
    let mut part = [0_u8; MAX_ANSWER];
    loop {
        // In steps of a second: between them it looks whether anybody still
        // reads what it will say.
        let left = end
            .saturating_duration_since(Instant::now())
            .clamp(Duration::from_millis(1), PAUSE);
        if stream.set_read_timeout(Some(left)).is_err() {
            return Said::Gone;
        }
        match stream.read(&mut part) {
            // The other end closed: without a word, or in the middle of one.
            Ok(0) if answer.is_empty() => return Said::Gone,
            Ok(0) => return Said::Other,
            Ok(read) => {
                answer.extend_from_slice(&part[..read]);
                if answer.contains(&b'\n') || answer.len() > MAX_ANSWER {
                    break;
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if Instant::now() >= end {
                    return Said::Late;
                }
                if is_abandoned() {
                    return Said::Abandoned;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Said::Gone,
        }
    }
    // Exactly one of the fixed lines, and nothing behind it.
    match Held::parse_answer(&answer) {
        Some(held) => Said::Answer(held),
        None => Said::Other,
    }
}
