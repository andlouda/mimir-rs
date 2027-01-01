//! The last word of the checking hook, told to the Mimir of its pane
//! (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas",
//! "Woher der Kern von der Frage weiß"; finding M1 of the review of
//! `d5067bfd..52146341`).
//!
//! Claude Code gets the strictest of what this program judged itself, what
//! the Mimir of the pane said, what every other Mimir of the user said, and
//! every way of failing. The Mimir of the pane knows only its own verdict.
//! Where it did not say "ask" and Claude Code asks all the same, that Mimir
//! took the dialog for one of the agent's own, and let an AI client answer
//! it with Enter: the one question that is kept for the user.
//!
//! So this program says it, before it answers Claude Code: one fixed line
//! with the mark of the pane, the word of the rule and the id of the call
//! ([`mimir_judge::call::asked_line`]), to the socket the variable of the
//! pane names. Nothing else of the call is in it.
//!
//! - Always where the last word is a question, also where the Mimir of the
//!   pane said so itself: that one cannot tell here whether its mark stands.
//! - And where it is none, with the id of the call
//!   ([`mimir_judge::call::settled_line`]): only then does that Mimir take a
//!   dialog about the call for the agent's own. What it said itself is no word
//!   about that: this program may be ended after it, or ask all the same
//!   (finding M3 a of the review of `43d38de9..c481c9e0`).
//! - A Mimir of before, which reads no question that names its call, hears it
//!   once more without the name.
//! - Never a wait that matters: the connection is made without blocking
//!   ([`super::check::reach_at_once`]), and the answer is waited for a short
//!   while only ([`PATIENCE`]). What comes back is not read for a verdict.
//! - No socket, no mark, nobody who listens: nothing is told, and the Mimir
//!   of the pane has its own rule for a dialog it heard nothing about.
//! - It never lets anything through. Whoever forges such a line has Mimir
//!   ask its user once more.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mimir_judge::call::{self, Decision, Verdict};

/// How long the Mimir of the pane may take to take the line, connecting
/// included. The run is over when this is, whatever comes back and however
/// slowly: the shell around the hook ends it two seconds after its own three
/// at the latest.
const PATIENCE: Duration = Duration::from_millis(300);

/// The rules by which an answer says that the line was not read: what a Mimir
/// answers to one, and what this program makes of no answer at all.
const REFUSALS: [&str; 2] = ["unreadable", "mimir_unreadable"];

/// Tells the Mimir of the pane whether Claude Code is about to ask its user
/// because of this program. `call`: the id of the call, if it has one and is
/// about a checked tool; without it there is no word that it asks nothing, and
/// a question names none.
pub(super) fn tell(verdict: &Verdict, call: Option<&str>) {
    let asks = verdict.decision == Decision::Ask;
    if !asks && call.is_none() {
        return;
    }
    let Some(mark) = std::env::var(super::MARK_VARIABLE)
        .ok()
        .filter(|mark| super::is_mark(mark))
    else {
        return;
    };
    let Some(named) = std::env::var_os(super::SOCKET_VARIABLE).map(PathBuf::from) else {
        return;
    };
    let rule = verdict.rule;
    let (line, older) = match call {
        Some(call) if !asks => (call::settled_line(&mark, call), None),
        Some(_) => (
            call::asked_line(&mark, rule, call),
            Some(call::asked_line(&mark, rule, None)),
        ),
        None => (call::asked_line(&mark, rule, None), None),
    };
    // On a thread of its own: whoever answers byte by byte holds that thread
    // and not the word for Claude Code. It goes with the program.
    let (done, over) = std::sync::mpsc::channel();
    let telling = std::thread::Builder::new().spawn(move || {
        let until = Instant::now() + PATIENCE;
        let say = |line: &[u8]| {
            let stream = super::check::reach_at_once(&named)?;
            Some(super::check::verdict_from(stream, line, until))
        };
        let said = say(&line);
        // A Mimir of before reads no line that names the call (`super::check`
        // says a call once more in the older form for the same reason).
        let is_refused = said.is_some_and(|said| REFUSALS.contains(&said.rule));
        if let Some(older) = older.filter(|_| is_refused && !REFUSALS.contains(&rule)) {
            let _ = say(&older);
        }
        let _ = done.send(());
    });
    if telling.is_ok() {
        let _ = over.recv_timeout(PATIENCE);
    }
}
