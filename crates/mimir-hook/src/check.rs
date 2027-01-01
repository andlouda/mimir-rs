//! `mimir-hook check`: the checking hook of `PreToolUse` on this machine
//! (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)").
//!
//! Claude Code starts it before a call of one of the checked tools. It
//! judges the call itself, by the rules the core has ([`mimir_judge`], the
//! same code), and then asks the Mimir of the pane, which also knows the
//! user's own patterns and writes the log. Claude Code gets the stricter of
//! the two: `deny` or `ask` with a fixed reason, nothing at all for `none`.
//! It never says `allow` for a verdict: only for a held call that was
//! answered with a yes in Mimir ([`super::hold`]).
//!
//! - **Its own verdict stands whatever the socket says** (finding Q1 of the
//!   sixth review). The socket is named by a variable, and an agent can
//!   start another one with a variable of its choice, or without it: a
//!   `none` from there lifts neither a denial nor a question.
//! - **That holds in auto mode of a pane too** (the owner's answer of 30
//!   December 2026: "Nein, Hook fragt weiter"; `docs/SPEC.md`, "Automodus
//!   eines Panes", "Hooks"). What follows is written and tested and switched
//!   off ([`call::HOOKS_FOLLOW_AUTO_MODE`]); the word `auto` is then no more
//!   than `none`. Switched on, that word from the Mimir of the pane, if the
//!   one that answers can be that ([`super::answerer`]), has this program
//!   leave out its own question about `rm` or about another machine, and only
//!   after it has found itself that nothing of the hard list is in the
//!   command ([`call::auto_leaves_out`]): no other question, no denial and no
//!   pattern of the user's own.
//! - **Who is asked** (finding R20 of the seventh review, bounded by
//!   finding J9 of the review of 24 December 2026 and finding K1 of the
//!   review of the second pass). The socket the variable names is the
//!   Mimir of the pane: it gets the call with the mark of the pane, has
//!   the whole patience, and whatever it says or fails to say counts.
//!   Beside it every other listener of this user in the places of Mimir's
//!   sockets ([`places`]) is asked, so that a variable an agent forged does not keep
//!   the call from the real Mimir.
//! - **No listener has to prove that it is Mimir** (finding K1). The proof
//!   of J9 opened `/proc/<pid>/exe` of the listener; Mimir makes itself not
//!   dumpable on the first line of its `main`, and then the kernel lets no
//!   other process of the same user open that link: the real Mimir could
//!   never pass, and only a forged listener could. Nothing else the kernel
//!   says about a process of the same user proves what it runs. **So a
//!   listener of this user in that place can read the command text and the
//!   working directory of every checked call, and can deny it or have it
//!   asked about; it can never allow anything.** What holds is the bounds:
//!   it never gets the mark of a pane; only its word for a rule counts
//!   (what another Mimir cannot tell, its own patterns behind a locked
//!   vault, too many checks in its second, no answer in time, is its
//!   affair and no question in a pane that is not its own); it has a short
//!   patience of its own ([`OTHER_PATIENCE`]); and one that does not take
//!   connections costs no wait at all ([`reach_at_once`]).
//! - **The strictest answer so far is what counts at the deadline**
//!   ([`SO_FAR`]): an answer that came is not lost because another one is
//!   still awaited.
//! - **What is refused by a name written out is found first,** in one pass
//!   over the call, before the judge reads it in every form: a call that
//!   keeps the judge busy past the three seconds is denied all the same,
//!   and not merely asked about (finding R21 of the seventh review). It is
//!   also found before the home of the user is looked up, which asks the
//!   system and has a deadline of its own ([`HOME_PATIENCE`]; finding K5
//!   of the review of the second pass): nothing this program waits for
//!   stands in front of the first look.
//! - Every failure is `ask`, unless its own verdict denies: no socket (or
//!   one others could reach), no answer within 2.5 seconds, an answer that
//!   is not one of the fixed lines, input that is no event or larger than
//!   8 MiB, a call too large for a line, a working directory that is none,
//!   a place of the sockets that cannot be read. Claude Code then asks its
//!   user. An emptied `MIMIR_HOOK_SOCKET` is no socket, not a missing
//!   variable.
//! - Where the call runs goes into the judgment and on to Mimir: the
//!   working directory of the event (`cwd`; finding R3 of the seventh
//!   review) and the home of this user from the account database
//!   ([`super::home`]; finding J4). A core that does not read a line with
//!   them is asked once more without (finding J8).
//! - The permission mode the event names goes on to Mimir as one word of a
//!   closed list, to be shown ([`mimir_judge::call::permission_mode`]). No
//!   verdict looks at it.
//! - It gets no more of the agent's environment than Mimir's two variables
//!   (`mimir_core::guard::CHECK_SHELL`).
//! - It ends with 0 and writes nothing to standard error, within three
//!   seconds whatever happens, and a third of one more in which it tells the
//!   Mimir of the pane its last word ([`super::asked`]).
//! - **Where the entry holds, a question never reaches Claude Code in a pane
//!   of Mimir** ([`super::hold`]; `docs/SPEC.md`, "Mimir fragt im eigenen
//!   Fenster: halten statt fragen"): every `ask` of the lines above is put to
//!   the Mimir of the pane instead, which asks its user in its own window,
//!   and the run waits for that answer, minutes if it has to. A yes is the
//!   one "allow", everything else a denial. Outside of a pane, for an entry
//!   that does not hold, and where the Mimir above is not proven (tmux),
//!   nothing of the above changes.
//!
//! # Only bar
//!
//! A word `bar=…` behind `check` is a bar list ([`mimir_judge::bar`]): the
//! user has the hook of this machine decide nothing else (`docs/SPEC.md`,
//! "Nur sperren auf diesem Rechner"). Its own verdict is then the one of that
//! mode. It is as strong as the file the entry stands in; the Mimir that is
//! asked goes by a sealed entry, and where that says nothing of the mode its
//! question stands, as the stricter one. A word that is no list is none, and
//! the hook asks at dangers.
//!
//! A build for tests (one with debug assertions) reads a few switches
//! behind `check` ([`Seams`]). A build that is installed has none of them:
//! whoever writes the entry of the hook cannot point it elsewhere.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use mimir_judge::bar;
use mimir_judge::call::{self, Call, Decision, Held, Verdict, MAX_CHECK_LINE};
use mimir_judge::command;
use serde_json::Value;

mod mimirs;
use mimirs::{other_sockets, places};

/// The most bytes of input that are read.
const MAX_INPUT: u64 = call::MAX_INPUT as u64;
/// How long the whole run may take.
const PATIENCE: Duration = Duration::from_millis(3000);
/// How long the Mimir of the pane may take to answer.
const ANSWER_PATIENCE: Duration = Duration::from_millis(2500);
/// How long before the end of the run nobody is waited for any more, so
/// that this program answers itself and is not cut off.
const MARGIN: Duration = Duration::from_millis(150);
/// How long another Mimir may take to answer: more than the second its
/// core takes for a verdict at most.
const OTHER_PATIENCE: Duration = Duration::from_millis(1200);
/// How long the connection to another listener may take: it is made
/// without blocking, and tried again this long while the listener does not
/// take it (its queue is full). A Mimir takes connections at once; whoever
/// does not is not asked, and costs this much and no more.
const CONNECT_PATIENCE: Duration = Duration::from_millis(60);
/// How long between two tries of such a connection.
const CONNECT_PAUSE: Duration = Duration::from_millis(10);
/// How long the account database may take to say where the home of this
/// user is. Reading `/etc/passwd` takes no time worth the name; a source
/// that takes longer than this is not waited for, and the judge reads
/// homes by their spelling.
const HOME_PATIENCE: Duration = Duration::from_millis(300);
/// The most bytes of an answer that are read.
const MAX_ANSWER: u64 = 64;
/// The socket in the runtime directory of each Mimir.
pub(super) const SOCKET: &str = "hook.sock";

/// What another listener says where it cannot tell, and what its silence,
/// a connection it does not take or an answer that is none comes to: no
/// word about this call.
const CANNOT_TELL: [&str; 10] = [
    "patterns_unknown",
    "rate",
    "late",
    "unreadable",
    call::NEWER,
    "too_long",
    "mimir_unreachable",
    "mimir_late",
    "mimir_unreadable",
    "check_failed",
];

/// The verdict of this program itself, once it has one: it stands also if
/// what comes after it takes too long or fails.
static OWN: OnceLock<Verdict> = OnceLock::new();
/// The id Claude Code gave the call, once it is known to be one of a checked
/// tool.
static CALL_ID: OnceLock<String> = OnceLock::new();
/// The pane is in auto mode, and [`OWN`] is a question that leaves out.
static LEFT_OUT: OnceLock<()> = OnceLock::new();
/// What one pass over the call found before the judge began: a denial for
/// a name that is written out. It stands where the judge itself does not
/// come to its end in time.
static FIRST: OnceLock<Verdict> = OnceLock::new();
/// The call as it was read, with where it runs, and the mode of its agent:
/// what is put to the Mimir of the pane where the call is held
/// ([`super::hold`]).
static WANTED: OnceLock<(Call, Option<&'static str>, Vec<String>)> = OnceLock::new();
/// The process that listened at the socket of the pane when the check was
/// asked there, as the kernel named it: only that one can be proven to be
/// the Mimir of the pane ([`super::answerer::proven_above`]).
static NAMED_LISTENER: OnceLock<u32> = OnceLock::new();
/// The strictest of what was heard so far, from whoever was asked: it
/// counts where the run comes to its deadline before everybody answered.
static SO_FAR: Mutex<Option<Verdict>> = Mutex::new(None);

/// What a build for tests can be told behind `check`, each as a switch and
/// its value. A build without debug assertions reads none of them.
#[derive(Default)]
struct Seams {
    /// `--runtime`: the directory in which the runtime directories of
    /// every Mimir of this user lie, instead of `/run/user/<uid>`. With it
    /// the place below `/tmp` is not looked at, unless `--fallback` names one.
    runtime: Option<PathBuf>,
    /// `--fallback`: the directory in which the runtime directory of a login
    /// without one lies, instead of `/tmp`.
    fallback: Option<PathBuf>,
    /// `--home`: the home of this user, instead of what the account
    /// database says.
    home: Option<String>,
    /// `--slow-judge`: how many milliseconds the judge takes longer.
    slow_judge: Option<Duration>,
    /// `--slow-home`: how many milliseconds the account database takes
    /// longer to say where the home is.
    slow_home: Option<Duration>,
    /// `--auto-mode`: `follow`, whatever
    /// [`call::HOOKS_FOLLOW_AUTO_MODE`] says, so that both ways are tested.
    follows_auto: bool,
    /// `--hold-patience`: how many milliseconds a held call waits for its
    /// answer, instead of the minutes it has.
    hold_patience: Option<Duration>,
    /// `--hold-unreached`: how many milliseconds a held call tries again to
    /// reach the Mimir of its pane.
    hold_unreached: Option<Duration>,
}

impl Seams {
    fn read(mut words: impl Iterator<Item = String>) -> Self {
        let mut seams = Self::default();
        if !cfg!(debug_assertions) {
            return seams;
        }
        while let (Some(switch), Some(value)) = (words.next(), words.next()) {
            match switch.as_str() {
                "--runtime" => seams.runtime = Some(PathBuf::from(value)),
                "--fallback" => seams.fallback = Some(PathBuf::from(value)),
                "--home" => seams.home = Some(value),
                "--auto-mode" => seams.follows_auto = value == "follow",
                "--slow-judge" => {
                    seams.slow_judge = value.parse().ok().map(Duration::from_millis);
                }
                "--slow-home" => {
                    seams.slow_home = value.parse().ok().map(Duration::from_millis);
                }
                "--hold-patience" => {
                    seams.hold_patience = value.parse().ok().map(Duration::from_millis);
                }
                "--hold-unreached" => {
                    seams.hold_unreached = value.parse().ok().map(Duration::from_millis);
                }
                _ => break,
            }
        }
        seams
    }
}

/// Takes one more answer into the strictest of this run and into what was
/// heard so far.
fn take(strictest: &mut Verdict, verdict: Verdict) {
    *strictest = strictest.or_stricter(verdict);
    if let Ok(mut so_far) = SO_FAR.lock() {
        *so_far = Some(match *so_far {
            Some(known) => known.or_stricter(verdict),
            None => verdict,
        });
    }
}

/// Whether the answer of another Mimir is its word for a rule: a denial,
/// or a question that is none of [`CANNOT_TELL`].
fn tells(verdict: &Verdict) -> bool {
    match verdict.decision {
        Decision::Deny => true,
        Decision::Ask => !CANNOT_TELL.contains(&verdict.rule),
        Decision::None => false,
    }
}

/// The program as `mimir-hook check`, with the words after that.
pub(crate) fn main(words: impl Iterator<Item = String>) {
    let begun = Instant::now();
    let mut words = words.peekable();
    let bar = words
        .next_if(|word| word.starts_with(bar::WORD_START))
        .and_then(|word| bar::from_word(&word));
    let seams = std::sync::Arc::new(Seams::read(words));
    let (done, finished) = mpsc::channel::<Verdict>();
    let of_worker = std::sync::Arc::clone(&seams);
    let worker = std::thread::Builder::new().spawn(move || {
        let verdict = std::panic::catch_unwind(|| run(&of_worker, bar.as_deref(), begun))
            .unwrap_or_else(|_| Verdict::ask("check_failed"));
        let _ = done.send(verdict);
    });
    // Whatever the work waits for, the answer comes in time; returning
    // ends the worker with the program.
    let told = match worker {
        Ok(_) => finished
            .recv_timeout(PATIENCE.saturating_sub(begun.elapsed()))
            .unwrap_or_else(|_| Verdict::ask("mimir_late")),
        Err(_) => Verdict::ask("check_failed"),
    };
    // With its own verdict, and with what was heard before the deadline.
    let mut verdict = told;
    let own = OWN.get().filter(|_| LEFT_OUT.get().is_none());
    if let Some(own) = own.or_else(|| FIRST.get()) {
        verdict = own.or_stricter(verdict);
    }
    if let Some(so_far) = SO_FAR.lock().ok().and_then(|so_far| *so_far) {
        verdict = verdict.or_stricter(so_far);
    }
    // A question is held where this entry holds and runs in a pane of Mimir:
    // never put to Claude Code there (`super::hold`). A yes is the one
    // "allow" this program ever says, for this call and no other;
    // everything else a denial with its own reason.
    // What Claude Code is told of a held call, in the place of the verdict.
    let mut word = None;
    if verdict.decision == Decision::Ask {
        match held(&verdict, &seams) {
            None => {}
            Some(Held::Yes) => {
                // A denial that was found while the call was held wins over
                // the yes: the judge may have needed longer than the three
                // seconds, and another Mimir may have answered late (finding
                // L1 of the review of `w-ask`).
                let late = [OWN.get().copied(), FIRST.get().copied()]
                    .into_iter()
                    .flatten()
                    .chain(SO_FAR.lock().ok().and_then(|so_far| *so_far))
                    .find(|found| found.decision == Decision::Deny);
                match late {
                    Some(denied) => verdict = denied,
                    None => {
                        word = Some(call::held_allow());
                        // For the Mimir of the pane: this program asks
                        // nothing.
                        verdict = Verdict::NONE;
                    }
                }
            }
            Some(Held::No(why)) => {
                word = Some(call::held_denial(why));
                verdict = Verdict::deny(verdict.rule);
            }
        }
    }
    // The last word: the Mimir of the pane hears it first (`super::asked`).
    super::asked::tell(&verdict, CALL_ID.get().map(String::as_str));
    // Exactly one line, also for no decision: the shell around the hook
    // (`mimir_core::guard::CHECK_SHELL`) takes no output for a failure.
    let line = word
        .or_else(|| call::hook_output(&verdict))
        .unwrap_or_else(|| "none".to_owned());
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(format!("{line}\n").as_bytes());
    let _ = stdout.flush();
}

/// Has a question held, where this entry holds and runs in a pane of Mimir
/// ([`super::hold::pane`]); `None` anywhere else, and the question goes to
/// Claude Code as before. A call that was never read whole, or is too large
/// for a line, cannot be put to anybody: that is a no.
fn held(verdict: &Verdict, seams: &Seams) -> Option<Held> {
    let (mark, named) = super::hold::pane()?;
    // Held only where the listener the check was asked of is proven to be
    // the Mimir above this program. Anywhere else (a session of tmux, a
    // Mimir that did not answer) the question goes to Claude Code as it did
    // before there was holding: no yes of an unproven listener may become
    // "allow" (finding H1 of the review of `w-ask`).
    let (places, unseen) = places(seams);
    let (others, not_asked) = other_sockets(Some(named.as_path()), &places);
    // A place that could not be looked at may hold a listener nobody saw.
    let listener = NAMED_LISTENER
        .get()
        .copied()
        .filter(|_| unseen.is_none() && not_asked.is_none());
    let proven = super::answerer::proven_above(&named, listener, &places, &others)?;
    let Some((call, mode, more)) = WANTED.get() else {
        return Some(Held::No("check_failed"));
    };
    let id = CALL_ID.get().map(String::as_str);
    let Some(line) = call.hold_line(&mark, *mode, verdict.rule, id, more) else {
        return Some(Held::No("too_long"));
    };
    let mut times = super::hold::Times::default();
    if let Some(patience) = seams.hold_patience {
        times.patience = patience;
    }
    if let Some(unreached) = seams.hold_unreached {
        times.unreached = unreached;
    }
    Some(super::hold::put(&named, &line, proven, &times))
}

/// The work of one run.
fn run(seams: &Seams, bar: Option<&[Vec<String>]>, begun: Instant) -> Verdict {
    let mut input = Vec::new();
    if std::io::stdin()
        .lock()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut input)
        .is_err()
    {
        return Verdict::ask("check_failed");
    }
    if input.len() as u64 > MAX_INPUT {
        return Verdict::ask("too_long");
    }
    let Ok(Value::Object(event)) = serde_json::from_slice::<Value>(&input) else {
        return Verdict::ask("check_failed");
    };
    let Some(tool) = event.get("tool_name").and_then(Value::as_str) else {
        return Verdict::ask("check_failed");
    };
    if !call::TOOLS.contains(&tool) {
        // A tool that is not checked: Claude Code's own rules.
        return Verdict::NONE;
    }
    if let Some(id) = event.get("tool_use_id").and_then(Value::as_str) {
        if call::is_call_id(id) {
            let _ = CALL_ID.set(id.to_owned());
        }
    }
    let Some(call) = event
        .get("tool_input")
        .filter(|input| input.is_object())
        .and_then(|input| Call::from_tool_input(tool, input))
    else {
        return Verdict::ask("check_failed");
    };
    // Where the call runs: a relative path in it is read from there
    // (finding R3 of the seventh review). A working directory that is
    // there and is none is not "no directory": the call is asked about, as
    // the core asks about a line with one (finding J16 of the review of 24
    // December 2026), after the judge has read it without a directory.
    let directory = match event.get(call::DIRECTORY) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(directory)) if call::is_directory(directory) => {
            Ok(Some(directory.as_str()))
        }
        Some(_) => Err(Verdict::ask("unreadable")),
    };
    let call = call.in_directory(directory.unwrap_or(None));
    // First what one pass finds, at any length and before anything is
    // waited for: the judge reads a call in many forms, and a call can be
    // made to keep it busy; the account database is asked of the system,
    // and a system can stall (finding K5).
    if spells_what_is_refused(&call) {
        let _ = FIRST.set(Verdict::deny("ssh_files"));
    }
    // Then the home of this user, as the account database has it: no
    // spelling tells a home that lies elsewhere (finding J4). Where the
    // database does not say it in time, homes are known by their spelling.
    let homes = match &seams.home {
        Some(home) => vec![home.clone()],
        None => super::home::homes(HOME_PATIENCE, seams.slow_home),
    };
    // And which file this very program is: a call that can change it is
    // asked about, wherever it was installed (finding J5).
    let program = std::env::current_exe().ok();
    let call = call
        .at_homes(homes.iter().map(String::as_str))
        .judged_by(program.as_deref().and_then(Path::to_str));
    // Kept for a question that is held: the call as it is judged, and the
    // mode of its agent, which only the Mimir of the pane hears.
    // With the names of the fields of the call that are neither judged nor
    // shown: a yes would cover them unseen (finding M3).
    let more = event
        .get("tool_input")
        .map(|input| call::unshown_fields(tool, input))
        .unwrap_or_default();
    let _ = WANTED.set((
        call.clone(),
        call::permission_mode(event.get(call::PERMISSION_MODE)),
        more,
    ));
    // The first look once more, now that the home is known: the
    // directory the call runs in may be a protected one in it.
    if !homes.is_empty() && spells_what_is_refused(&call) {
        let _ = FIRST.set(Verdict::deny("ssh_files"));
    }
    if let Some(longer) = seams.slow_judge {
        std::thread::sleep(longer);
    }
    // Then the judge, before anything is asked of anybody.
    let own = *OWN.get_or_init(|| match bar {
        Some(bar) => call::verdict_only_bar(&call, bar, false),
        None => call::verdict(&call, &[]),
    });
    // A working directory that is none: the call was judged without one,
    // by what it spells, and is asked about at least; nobody is sent a
    // line a core would call unreadable. Before, the judge did not run at
    // all for such a call, and what it denies without a name written out
    // (`cat ~/.s?h/id*`) was a question: an agent brings such a directory
    // about with `mkdir` and `cd` (finding K11 of the review of the second
    // pass).
    if let Err(unreadable) = directory {
        return own.or_stricter(unreadable);
    }

    let mark = std::env::var(super::MARK_VARIABLE)
        .ok()
        .filter(|mark| super::is_mark(mark))
        .unwrap_or_default();
    // The Mimir of the pane gets the mark; nobody else does.
    // And the mode of the agent, which is about its pane alone.
    let mode = call::permission_mode(event.get(call::PERMISSION_MODE));
    let Some(with_mark) = Lines::of(&call, Some(&mark), mode) else {
        return Verdict::ask("too_long");
    };
    let Some(without_mark) = Lines::of(&call, None, None) else {
        return Verdict::ask("too_long");
    };
    let named = std::env::var_os(super::SOCKET_VARIABLE).map(PathBuf::from);
    let (places, unseen) = places(seams);
    let (others, not_asked) = other_sockets(named.as_deref(), &places);
    let follows_auto = call::HOOKS_FOLLOW_AUTO_MODE || seams.follows_auto;
    let known = (named.clone(), others.clone());

    let asked = Instant::now();
    // Nobody is waited for beyond the end of the run.
    let end = begun + PATIENCE.saturating_sub(MARGIN);
    let until_named = (asked + ANSWER_PATIENCE).min(end);
    let until_other = (asked + OTHER_PATIENCE).min(end);
    let (said, answers) = mpsc::channel::<Answer>();
    let mut waiting = Waiting::default();
    // Of what was heard; its own verdict comes to it at the end.
    let mut strictest = Verdict::NONE;
    // What another Mimir asks that auto mode of the pane may leave out: it
    // judges by the same rules and does not know the pane.
    let mut by_the_same_rule = Verdict::NONE;

    if let Some(named) = named {
        waiting.named = true;
        let said = said.clone();
        let asked = std::thread::Builder::new().spawn(move || {
            // The socket of the pane must be there. Who listens is kept of
            // the very connection the answer comes over.
            let listener = std::cell::Cell::new(None);
            let reached = || {
                let stream = reach(&named)?;
                listener.set(super::answerer::listener_of(&stream));
                Some(stream)
            };
            let verdict = with_mark.ask(reached(), until_named, reached);
            let _ = said.send(Answer::Named(verdict, listener.get()));
        });
        if asked.is_err() {
            take(&mut strictest, Verdict::ask("check_failed"));
            waiting.named = false;
        }
    }
    for socket in others {
        let (said, lines) = (said.clone(), without_mark.clone());
        let asked = std::thread::Builder::new().spawn(move || {
            // Never the mark, and never a wait for a connection:
            // one that does not take it said nothing.
            let reached = || reach_at_once(&socket);
            let verdict = lines.ask(reached(), until_other, reached);
            let _ = said.send(Answer::Other(verdict));
        });
        // One that cannot be asked is one that said nothing.
        if asked.is_ok() {
            waiting.others += 1;
        }
    }
    // More directories than are looked into, or a place that cannot be read:
    // who was not asked might have had a rule for the call.
    for not_asked in unseen.into_iter().chain(not_asked) {
        take(&mut strictest, not_asked);
    }
    drop(said);

    while waiting.any() {
        let now = Instant::now();
        // Whoever ran out of time is no longer waited for. The Mimir of
        // the pane that did not answer is a question; another one that did
        // not is not (see the head of this file).
        if waiting.named && now >= until_named {
            waiting.named = false;
            take(&mut strictest, Verdict::ask("mimir_late"));
        }
        if now >= until_other {
            waiting.others = 0;
        }
        let Some(next) = waiting.next_deadline(until_named, until_other) else {
            break;
        };
        match answers.recv_timeout(next.saturating_duration_since(now)) {
            Ok(Answer::Named(verdict, listener)) => {
                waiting.named = false;
                if let Some(listener) = listener {
                    let _ = NAMED_LISTENER.set(listener);
                }
                if follows_auto
                    && verdict == Verdict::AUTO
                    && call::auto_leaves_out(&call, &[], &own)
                    && super::answerer::is_of_the_pane(&known, listener, &places)
                {
                    let _ = LEFT_OUT.set(());
                }
                take(&mut strictest, verdict);
            }
            Ok(Answer::Other(verdict)) => {
                waiting.others = waiting.others.saturating_sub(1);
                if follows_auto && call::auto_leaves_out(&call, &[], &verdict) {
                    by_the_same_rule = verdict;
                } else if tells(&verdict) {
                    take(&mut strictest, verdict);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // Everybody ended; who said nothing is dealt with above.
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if waiting.named {
                    take(&mut strictest, Verdict::ask("check_failed"));
                }
                break;
            }
        }
    }
    if LEFT_OUT.get().is_some() {
        return strictest;
    }
    own.or_stricter(by_the_same_rule).or_stricter(strictest)
}

/// Whom the run still waits for.
#[derive(Default)]
struct Waiting {
    /// The Mimir of the pane has not answered yet.
    named: bool,
    /// How many other listeners have not answered yet.
    others: usize,
}

impl Waiting {
    fn any(&self) -> bool {
        self.named || self.others > 0
    }

    /// The earliest moment at which somebody who is waited for runs out of
    /// time.
    fn next_deadline(&self, named: Instant, other: Instant) -> Option<Instant> {
        [
            self.named.then_some(named),
            (self.others > 0).then_some(other),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// What one of those who were asked sends back.
enum Answer {
    /// The Mimir of the pane, or what its silence comes to, and the process
    /// that listens there, as the kernel says it.
    Named(Verdict, Option<u32>),
    /// Another listener in the place of Mimir's sockets answered, or
    /// what its silence comes to.
    Other(Verdict),
}

/// The call as it is said to a core: the newest form first, and each older
/// one for a core that does not read the one before (finding J8). With the
/// permission mode, with where the call runs, and with neither.
#[derive(Clone)]
struct Lines {
    newer: Vec<Vec<u8>>,
    plain: Vec<u8>,
}

impl Lines {
    /// `None` if the call is too large for a line.
    fn of(call: &Call, mark: Option<&str>, mode: Option<&'static str>) -> Option<Self> {
        let plain = call.plain_check_line(mark);
        if plain.len() > MAX_CHECK_LINE + 1 {
            return None;
        }
        let moded = mode.map(|mode| call.moded_check_line(mark, mode));
        let placed = call.is_placed().then(|| call.check_line(mark));
        let newer = [moded, placed]
            .into_iter()
            .flatten()
            .filter(|line| line.len() <= MAX_CHECK_LINE + 1)
            .collect();
        Some(Self { newer, plain })
    }

    /// Asks whoever is at the other end of `first`, until `until`: in the
    /// newest form, and in the next older one, over a connection that
    /// `again` makes, as often as the core says that it does not read that.
    /// Nobody at the other end is "unreachable".
    fn ask(
        &self,
        first: Option<UnixStream>,
        until: Instant,
        again: impl Fn() -> Option<UnixStream>,
    ) -> Verdict {
        let say = |stream: Option<UnixStream>, line: &[u8]| match stream {
            Some(stream) => verdict_from(stream, line, until),
            None => Verdict::ask("mimir_unreachable"),
        };
        let mut stream = first;
        for line in &self.newer {
            let told = say(stream, line);
            let not_read =
                told.decision == Decision::Ask && matches!(told.rule, "unreadable" | call::NEWER);
            if !not_read {
                return told;
            }
            stream = again();
        }
        say(stream, &self.plain)
    }
}

/// Whether a call spells what is refused, by one pass over its fields: a
/// command by the names written out in it, a path as it stands, and the
/// directory it runs in. Never more than the judge refuses for a path; for
/// a command it is the look the judge itself takes at one too long to be
/// read.
fn spells_what_is_refused(call: &Call) -> bool {
    let homes = call.homes();
    call.directory().is_some_and(|directory| {
        command::directory_is_protected(&command::at_home(directory, &homes))
    }) || call.judged().any(|(name, value)| {
        if name == "command" {
            command::spells_barred_name(value)
        } else {
            command::path_names_ssh_files(value)
        }
    })
}

/// A connection to a socket that only this user can have made, if somebody
/// listens there.
fn reach(socket: &Path) -> Option<UnixStream> {
    if !super::is_private_socket(socket) {
        return None;
    }
    UnixStream::connect(socket).ok()
}

/// A connection to such a socket that is made without waiting for
/// whoever listens: where the listener does not take connections (its
/// queue is full) a blocking `connect` waits for as long as it likes, and
/// every checked call of every agent would wait with it. Tried again for
/// [`CONNECT_PATIENCE`], then nobody is there. The connection itself
/// blocks again, with the deadlines [`verdict_from`] sets.
pub(super) fn reach_at_once(socket: &Path) -> Option<UnixStream> {
    use rustix::net::{
        connect, socket_with, AddressFamily, SocketAddrUnix, SocketFlags, SocketType,
    };
    if !super::is_private_socket(socket) {
        return None;
    }
    let address = SocketAddrUnix::new(socket).ok()?;
    let until = Instant::now() + CONNECT_PATIENCE;
    loop {
        let end = socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )
        .ok()?;
        match connect(&end, &address) {
            Ok(()) => {
                let stream = UnixStream::from(end);
                stream.set_nonblocking(false).ok()?;
                return Some(stream);
            }
            // The queue of the listener is full.
            Err(error) if error == rustix::io::Errno::AGAIN && Instant::now() < until => {
                std::thread::sleep(CONNECT_PAUSE);
            }
            Err(_) => return None,
        }
    }
}

/// What the Mimir at the other end says of the call in `line`, if it says
/// it before `until`.
pub(super) fn verdict_from(mut stream: UnixStream, line: &[u8], until: Instant) -> Verdict {
    let left = until
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1));
    if stream.set_write_timeout(Some(left)).is_err() || stream.set_read_timeout(Some(left)).is_err()
    {
        return Verdict::ask("check_failed");
    }
    if stream.write_all(line).is_err() || stream.shutdown(std::net::Shutdown::Write).is_err() {
        return Verdict::ask("mimir_unreachable");
    }
    let mut answer = Vec::new();
    let read = BufReader::new(&stream)
        .take(MAX_ANSWER)
        .read_until(b'\n', &mut answer);
    if read.is_err() {
        return Verdict::ask(if Instant::now() >= until {
            "mimir_late"
        } else {
            "mimir_unreadable"
        });
    }
    // Exactly one of the fixed lines, or a question.
    Verdict::parse_answer(&answer).unwrap_or_else(|| Verdict::ask("mimir_unreadable"))
}
