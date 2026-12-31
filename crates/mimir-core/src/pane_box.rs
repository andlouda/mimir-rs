//! The box a pane on this machine runs in (`docs/SPEC.md`, "Laufzeit eines
//! Panes"): the program `mimir box`, which is started as the program of the
//! pane, and what the core knows about it ([`Boxes`]).
//!
//! How a box is made is `mimir_box`'s; which places it hides is worked out in
//! [`plan`], who listens on this machine in [`listeners`], why a machine makes
//! none in [`why`].
//!
//! `mimir box` has to run before anything else in the process: a process with
//! a second thread cannot leave its namespaces, and one that is not dumpable
//! (`crate::harden`) cannot set up the numbers of the new one.

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use mimir_box::Job;
use mimir_proto::WhyNoBox;

use crate::installed::Layout;
use plan::{Bases, Found, What};

pub(crate) mod inside;
mod listeners;
mod plan;
mod why;

pub use mimir_box::{Refused, Step as BoxStep, NOT_MADE};

/// The word that makes `mimir` a box.
pub const WORD: &str = "box";
/// What stands before the program.
const PROGRAM: &str = "--";
/// Makes a box around nothing and says whether that went well.
const TRY: &str = "--try";
/// The first process inside: the directory follows, then the program.
const FIRST: &str = "--first";
/// The first process inside of a box that is only tried.
const END: &str = "--end";
/// The switches with the places the core knows, one place behind each.
const ENTRIES: &str = "--entries";
const SETTINGS: &str = "--settings";
const STATE: &str = "--state";
const SOCKETS: &str = "--sockets";
const TMUX: &str = "--tmux";
/// A program that is started outside and must not be changed from inside.
const STARTED: &str = "--program";
/// A link that leads to one of these places; its directories are held.
const LINK: &str = "--link";
/// What the file of the program is called.
const NAME: &str = "mimir";
/// How long a box that is tried may take.
const TRY_PATIENCE: Duration = Duration::from_secs(5);
/// How old the directory of a box has to be before it counts as left behind.
const YOUNG: Duration = Duration::from_secs(60);
/// The most that is read of what it says.
const MOST_SAID: u64 = 1024;

/// How a run as `mimir box` ended.
#[derive(Debug)]
pub enum Ended {
    /// With the exit code of the program.
    Code(u8),
    /// The box was not made, or its program not started. Nothing of it runs.
    Refused(Refused),
    /// The arguments are none of a box.
    Usage,
}

/// Whether this process is about to be a box whose word will count for nobody
/// (`docs/SPEC.md`, "Wer verbunden hat"): Mimir knows the first process of a
/// pane, and the one that process started, and this is neither. `mimir mcp`
/// and the hooks are then turned away in it, and the pane says so before its
/// program starts.
///
/// The first process of a pane leads the session of its terminal: Mimir and
/// tmux both start it so.
pub fn is_unknown_to_mimir() -> bool {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_none_or(|word| word != WORD) {
        return false;
    }
    if !matches!(read(arguments.collect()), Some(Asked::Run { .. })) {
        return false;
    }
    let first = rustix::process::getsid(None).ok();
    first != Some(rustix::process::getpid()) && first != rustix::process::getppid()
}

/// Runs this process as a box if its first argument says so. For the first
/// lines of `main`, before there is a second thread and before
/// [`crate::harden::harden`].
pub fn run_if_asked() -> Option<Ended> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next()? != WORD {
        return None;
    }
    Some(match read(arguments.collect()) {
        Some(Asked::Run { bases, program }) => {
            ended(job(&bases, FIRST, program).and_then(|job| mimir_box::run(&job)))
        }
        Some(Asked::Try { bases }) => {
            let tried = job(&bases, END, Vec::new()).and_then(|job| mimir_box::try_out(&job));
            if let Err(refused) = &tried {
                println!("{}", why::said(refused));
            }
            ended(tried.map(|()| 0))
        }
        Some(Asked::First { directory, program }) => {
            ended(mimir_box::first_inside(directory, &program))
        }
        Some(Asked::End) => ended(mimir_box::end_inside()),
        None => Ended::Usage,
    })
}

fn ended(how: Result<u8, Refused>) -> Ended {
    match how {
        Ok(code) => Ended::Code(code),
        Err(refused) => Ended::Refused(refused),
    }
}

/// What the arguments behind the word ask for.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    Run {
        bases: Bases,
        program: Vec<OsString>,
    },
    Try {
        bases: Bases,
    },
    First {
        directory: PathBuf,
        program: Vec<OsString>,
    },
    End,
}

/// Reads them. `None` for anything that is not said exactly so.
fn read(arguments: Vec<OsString>) -> Option<Asked> {
    let mut arguments = arguments.into_iter();
    let mut bases = Bases::default();
    let mut only_try = false;
    while let Some(argument) = arguments.next() {
        match argument.to_str()? {
            END => return Some(Asked::End),
            FIRST => {
                let directory = PathBuf::from(arguments.next()?);
                let program: Vec<OsString> = arguments.collect();
                return (!program.is_empty()).then_some(Asked::First { directory, program });
            }
            TRY => only_try = true,
            PROGRAM => {
                let program: Vec<OsString> = arguments.collect();
                return (!only_try && !program.is_empty()).then_some(Asked::Run { bases, program });
            }
            switch => {
                let places = places_behind(&mut bases, switch)?;
                let place = PathBuf::from(arguments.next()?);
                if !place.is_absolute() {
                    return None;
                }
                places.push(place);
            }
        }
    }
    only_try.then_some(Asked::Try { bases })
}

/// The places a switch adds to; `None` for what is no switch.
fn places_behind<'a>(bases: &'a mut Bases, switch: &str) -> Option<&'a mut Vec<PathBuf>> {
    match switch {
        ENTRIES => Some(&mut bases.entries),
        SETTINGS => Some(&mut bases.settings),
        STATE => Some(&mut bases.state),
        SOCKETS => Some(&mut bases.sockets),
        TMUX => Some(&mut bases.tmux),
        STARTED => Some(&mut bases.programs),
        LINK => Some(&mut bases.links),
        _ => None,
    }
}

/// The job of a box: what it hides, worked out from what the core said and
/// from the environment of this process.
fn job(bases: &Bases, first: &str, program: Vec<OsString>) -> Result<Job, Refused> {
    // Before the machine is looked at: that root has no box is a word about
    // the machine, and nothing found on the way there may stand before it.
    if crate::own_user() == 0 {
        return Err(Refused {
            step: BoxStep::Root,
            error: io::Error::other("root keeps every right in a box"),
            path: None,
        });
    }
    let here = Bases::of(|name| std::env::var(name).ok(), crate::own_user());
    let plan = planned(&bases.clone().and(here), &|name| std::env::var_os(name))?;
    Ok(Job {
        plan,
        forget: plan::FORGET.map(OsString::from).to_vec(),
        first: vec![WORD.into(), first.into()],
        program,
    })
}

/// The plan for these places on this machine, as it is now.
fn planned(
    bases: &Bases,
    variable: &dyn Fn(&str) -> Option<OsString>,
) -> Result<mimir_box::Plan, Refused> {
    let machine = plan::Machine {
        user: crate::own_user(),
        variable,
        list: &in_directory,
        can_change: &crate::who_writes::can_change,
        sockets: &listeners::of_the_machine,
        names: &|link| std::fs::read_link(link).ok(),
        whole: &|name| std::fs::canonicalize(name).ok(),
    };
    plan::plan(bases, &machine)
}

/// What lies in a directory; nothing where there is none.
fn in_directory(directory: &Path) -> Found {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Vec::new())
        }
        Err(error) => return Err(error),
    };
    entries
        .map(|entry| {
            let entry = entry?;
            let kind = entry.file_type()?;
            let what = if kind.is_dir() {
                What::Directory
            } else if kind.is_symlink() {
                What::Link
            } else {
                What::Other
            };
            Ok((entry.file_name(), what))
        })
        .collect()
}

/// The boxes of a run: whether this machine makes them, asked once, and the
/// command line of one.
#[derive(Debug)]
pub struct Boxes {
    /// The program `mimir`.
    program: PathBuf,
    /// Which file lay there when this run began.
    file: Option<(u64, u64)>,
    bases: Bases,
    /// What is hidden has to be there before: a directory that is made later
    /// would be seen in every box that is older.
    make: Vec<PathBuf>,
    /// The bases without a link in their paths, as they were before the first
    /// box: a link that is laid somewhere else afterwards moves nothing.
    settled: OnceLock<Bases>,
    /// The answer of the machine: that it makes boxes, or a reason of its own
    /// not to. Every other failure is asked anew (finding A5).
    tried: Mutex<Option<Result<(), WhyNoBox>>>,
    /// The link on the way to one of `make` that was found last.
    link: Mutex<Option<PathBuf>>,
    /// What the box that was tried last said of its failure, where the
    /// reason is no other than [`WhyNoBox::Unknown`]: step, number of the
    /// error and place (`why::said`).
    said: Mutex<Option<String>>,
}

impl Boxes {
    /// Boxes made by `program` (this very program), for the Mimir this
    /// process is in this environment.
    pub fn new(program: PathBuf, variable: impl Fn(&str) -> Option<String>) -> Self {
        let mimir = crate::instance::current();
        let mut make = Vec::new();
        if let Some(data) = mimir.data(&variable) {
            let hooks = crate::claude_hooks::mimir_settings_path(&data);
            make.extend(hooks.parent().map(Path::to_owned));
        }
        if let Some(settings) = mimir.configuration(&variable) {
            make.push(settings.join(crate::client_keys::KEY_DIRECTORY));
        }
        make.extend(mimir.vault(&variable));
        make.extend(mimir.record(&variable));
        make.extend(mimir.state(&variable));
        if let Some(sockets) = mimir.runtime(&variable) {
            make.push(sockets.join(crate::ssh::CONTROL_DIRECTORY));
            make.push(sockets.join(crate::ssh_keys::RUNTIME_DIRECTORY));
            make.push(sockets.join(crate::remote_hooks::HOST_SOCKETS));
        }
        let user = crate::own_user();
        // Without it the first tmux server of the user would make it later,
        // and be seen in the boxes that are older (finding A7). The one below
        // `/tmp` is in no box.
        if variable("TMUX_TMPDIR").is_some_and(|directory| Path::new(&directory).is_dir()) {
            let socket = mimir.tmux_socket(&variable, user);
            make.extend(socket.parent().map(Path::to_owned));
        }
        // A path without links names the file itself: a link that is laid
        // elsewhere later does not lead to another program.
        let program = std::fs::canonicalize(&program).unwrap_or(program);
        let installation = Layout::of(&variable);
        let mut bases = Bases::of(variable, user);
        bases.programs = started_outside(&program, installation, crate::helpers::settle());
        Self {
            file: which_file(&program),
            program,
            bases,
            make,
            settled: OnceLock::new(),
            tried: Mutex::new(None),
            link: Mutex::new(None),
            said: Mutex::new(None),
        }
    }

    /// Hides this socket of a tmux server as well.
    #[must_use]
    pub fn hiding_server(mut self, socket: PathBuf) -> Self {
        self.bases.tmux.push(socket);
        self
    }

    /// Whether a box is made here now. Waits for it, so not for the core's own
    /// task.
    pub fn can(&self) -> Result<(), WhyNoBox> {
        // First: a machine that makes none has no use for the others.
        self.machine_makes_them()?;
        self.nothing_was_moved()
    }

    /// Whether this machine makes a box: tried with every step, by the program
    /// that makes them. Tried once where the machine itself answers, and again
    /// at the next question where something else was in the way: that says
    /// nothing about the next time, and a program may have brought it about.
    fn machine_makes_them(&self) -> Result<(), WhyNoBox> {
        let mut tried = self.tried.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = *tried {
            return known;
        }
        let now = self.try_one();
        if now.map_or_else(WhyNoBox::is_machines, |()| true) {
            *tried = Some(now);
        }
        now
    }

    /// The answer of the machine if it is known, without waiting.
    pub fn known(&self) -> Option<Result<(), WhyNoBox>> {
        *self.tried.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What a program of the user can change at any time, and so is asked
    /// before every box: the file of the program, and the ways to Mimir's
    /// directories.
    fn nothing_was_moved(&self) -> Result<(), WhyNoBox> {
        self.is_the_same_program()?;
        let link = self
            .make
            .iter()
            .find_map(|place| crate::who_writes::link_the_user_can_move(place));
        let is_there = link.is_some();
        *self.link.lock().unwrap_or_else(PoisonError::into_inner) = link;
        if is_there {
            Err(WhyNoBox::LinkOnTheWay)
        } else {
            Ok(())
        }
    }

    /// The link that was in the way when it was last asked
    /// ([`WhyNoBox::LinkOnTheWay`]), without asking anew.
    pub fn link(&self) -> Option<PathBuf> {
        let link = self.link.lock().unwrap_or_else(PoisonError::into_inner);
        link.clone()
    }

    /// What the box that was tried last said where nothing else says why it
    /// failed ([`WhyNoBox::Unknown`]): the word of the step, the number of
    /// the error and, where there is one, the place, in that order with a
    /// blank between. Without asking anew.
    pub fn said(&self) -> Option<String> {
        let said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        said.clone()
    }

    /// Where Mimir's directories are, for every box of this run, with their
    /// links resolved. Not before it is known that nobody can lay one
    /// elsewhere, or it would be settled on what a program chose.
    fn settled(&self) -> &Bases {
        self.settled.get_or_init(|| self.bases.clone().resolved())
    }

    fn make_missing(&self) {
        for directory in &self.make {
            // One that cannot be made is not made later either, or not by
            // this user.
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(directory);
        }
    }

    /// Keeps what a box that was tried said, or forgets what the last said.
    fn keep(&self, said: Option<String>) {
        *self.said.lock().unwrap_or_else(PoisonError::into_inner) = said;
    }

    fn try_one(&self) -> Result<(), WhyNoBox> {
        // What an earlier one said is no word about this one.
        self.keep(None);
        self.is_the_same_program()?;
        self.make_missing();
        // As they are now, and settled by the first real box: this one runs
        // nothing.
        let places = places(&self.bases.clone().resolved()).ok_or(WhyNoBox::Unknown)?;
        let mut command = std::process::Command::new(&self.program);
        command
            .arg(WORD)
            .args(places)
            .arg(TRY)
            .env_remove(crate::client_keys::KEY_VARIABLE)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child =
            crate::spawn::start_blocking(&mut command).map_err(|_| WhyNoBox::Unknown)?;
        let until = Instant::now() + TRY_PATIENCE;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                late => {
                    let _ = child.kill();
                    let _ = child.wait();
                    // It had no time to take its directories away.
                    remove_what_a_late_box_left();
                    return Err(late.map_or(WhyNoBox::Unknown, |_| WhyNoBox::TooSlow));
                }
            }
        };
        if status.success() {
            return Ok(());
        }
        let mut said = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            let _ = io::Read::read_to_end(&mut io::Read::take(stdout, MOST_SAID), &mut said);
        }
        // A name may be cut in the middle of a sign.
        let said = String::from_utf8_lossy(&said);
        let reason = why::why(&said, &why::Facts::of_this_machine());
        if reason == WhyNoBox::Unknown {
            self.keep(why::kept(&said));
        }
        Err(reason)
    }

    /// Whether the file at the path of the program is still the one this run
    /// was started from. Another one would run outside every box (finding A1).
    fn is_the_same_program(&self) -> Result<(), WhyNoBox> {
        match (self.file, which_file(&self.program)) {
            (Some(then), Some(now)) if then == now => Ok(()),
            (None, None) => Err(WhyNoBox::NoProgram),
            _ => Err(WhyNoBox::ProgramReplaced),
        }
    }

    /// The command line that runs `program` in a box. Makes the directories
    /// that are to be hidden, where they are not there yet.
    pub fn command(&self, program: Vec<String>) -> Result<Vec<String>, WhyNoBox> {
        // Before anything is made: nothing is laid where a link leads.
        self.nothing_was_moved()?;
        self.make_missing();
        // A path that is no text cannot be handed on.
        let mimir = self.program.to_str().ok_or(WhyNoBox::Unknown)?;
        let mut words = vec![mimir.to_owned(), WORD.to_owned()];
        words.extend(places(self.settled()).ok_or(WhyNoBox::Unknown)?);
        words.push(PROGRAM.to_owned());
        words.extend(program);
        Ok(words)
    }
}

/// These places as switches. `None` where a path is no text.
fn places(bases: &Bases) -> Option<Vec<String>> {
    let mut words = Vec::new();
    for (switch, places) in [
        (ENTRIES, &bases.entries),
        (SETTINGS, &bases.settings),
        (STATE, &bases.state),
        (SOCKETS, &bases.sockets),
        (TMUX, &bases.tmux),
        (STARTED, &bases.programs),
        (LINK, &bases.links),
    ] {
        for place in places {
            words.push(switch.to_owned());
            words.push(place.to_str()?.to_owned());
        }
    }
    Some(words)
}

/// The programs somebody starts outside every box and the user could replace:
/// `program` of this run with its hook, those of the installation wherever
/// this run was started from (finding N3), and these helpers (finding N2).
fn started_outside(
    program: &Path,
    installation: Option<Layout>,
    helpers: Vec<PathBuf>,
) -> Vec<PathBuf> {
    let mut programs = vec![program.to_owned()];
    let others = crate::claude_hooks::hook_program_path(program)
        .into_iter()
        .chain(
            installation
                .into_iter()
                .flat_map(|layout| layout.programs()),
        )
        .chain(helpers);
    for other in others {
        if !programs.contains(&other) {
            programs.push(other);
        }
    }
    programs
}

/// Removes what boxes left in `/tmp` and `/dev/shm` whose outer process was
/// killed (finding N7), beside whoever calls this: it may be much. For the
/// start of a run.
pub fn remove_what_boxes_left() {
    beside_the_caller(remove_left_by_boxes);
}

/// The same for a box that was tried and ended for being slow, as soon as
/// what it left is old enough to be told from one that is being made
/// (finding L5).
fn remove_what_a_late_box_left() {
    beside_the_caller(|| {
        std::thread::sleep(YOUNG + Duration::from_secs(1));
        remove_left_by_boxes();
    });
}

fn remove_left_by_boxes() {
    for shared in plan::SHARED {
        // What stays is only in the way: the next start tries again.
        let _ = mimir_box::remove_left_in(Path::new(shared), YOUNG);
    }
}

/// Runs this on a thread of its own. Where there is none, it is left for the
/// next start.
fn beside_the_caller(work: fn()) {
    let _ = std::thread::Builder::new()
        .name("left-by-boxes".to_owned())
        .spawn(work);
}

/// Which file lies at a path.
fn which_file(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let about = std::fs::metadata(path).ok()?;
    Some((about.dev(), about.ino()))
}

/// What tmux is asked about each pane of a session: `1` where the command it
/// started the pane with begins as [`Boxes::command`] writes it, with the
/// program `mimir` and the word `box`. That says what the pane was opened as,
/// also after Mimir was started anew; what a process says of itself proves
/// nothing.
///
/// tmux compares, and not Mimir: a command may hold line breaks, and one line
/// of the answer would then not be one pane (finding B4). tmux puts a path
/// with a blank or signs of a shell in double quotes: both ways to write it
/// count.
pub(crate) const ASKED_OF_TMUX: &str =
    r##"#{m/r:^([^ "]*/mimir|"[^"]*/mimir") box ,#{pane_start_command}}"##;

/// Reads the answer: whether every pane of the session is in a box. One that
/// somebody split off by hand is not.
pub(crate) fn all_in_boxes(answer: &str) -> bool {
    !answer.is_empty() && answer.lines().all(|line| line == "1")
}

/// The first processes of the panes that are in a box, from an answer with
/// one line for each pane: what tmux says to [`ASKED_OF_TMUX`], a blank, and
/// the number of its first process. A line that does not read is no such
/// pane.
pub(crate) fn boxed_among(answer: &str) -> Vec<u32> {
    answer
        .lines()
        .filter_map(|line| line.strip_prefix("1 ")?.parse().ok())
        .filter(|process| *process != 0)
        .collect()
}

#[cfg(test)]
#[path = "pane_box/tests.rs"]
mod tests;
