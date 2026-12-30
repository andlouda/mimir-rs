//! The box a pane on this machine runs in (`docs/SPEC.md`, "Laufzeit eines
//! Panes"): the program `mimir box`, which is started as the program of the
//! pane, and what the core knows about it ([`Boxes`]).
//!
//! How a box is made is `mimir_box`'s; which places it hides is worked out in
//! [`plan`], why a machine makes none in [`why`].
//!
//! `mimir box` has to run before anything else in the process: a process with
//! a second thread cannot leave its namespaces, and one that is not dumpable
//! (`crate::harden`) cannot set up the numbers of the new one.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use mimir_box::{Job, Step};
use mimir_proto::WhyNoBox;

use plan::Bases;

pub(crate) mod inside;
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
/// What the file of the program is called.
const NAME: &str = "mimir";
/// How long a box that is tried may take.
const TRY_PATIENCE: Duration = Duration::from_secs(5);
/// The most that is read of what it says.
const MOST_SAID: u64 = 256;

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

/// Runs this process as a box if its first argument says so. For the first
/// lines of `main`, before there is a second thread and before
/// [`crate::harden::harden`].
pub fn run_if_asked() -> Option<Ended> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next()? != WORD {
        return None;
    }
    Some(match read(arguments.collect()) {
        Some(Asked::Run { bases, program }) => ended(job(&bases, FIRST, program).and_then(|job| {
            mimir_box::run(&job)
        })),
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
        Some(Asked::End) => Ended::Code(0),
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
                return (!only_try && !program.is_empty())
                    .then_some(Asked::Run { bases, program });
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
        _ => None,
    }
}

/// The job of a box: what it hides, worked out from what the core said and
/// from the environment of this process.
fn job(bases: &Bases, first: &str, program: Vec<OsString>) -> Result<Job, Refused> {
    let user = crate::own_user();
    let here = Bases::of(|name| std::env::var(name).ok(), user);
    let variable = |name: &str| std::env::var_os(name);
    let hide = plan::plan(&bases.clone().and(here), variable, user, &in_directory).map_err(
        |error| Refused {
            step: Step::Hide,
            error,
            path: None,
        },
    )?;
    Ok(Job {
        hide,
        forget: plan::FORGET.map(OsString::from).to_vec(),
        first: vec![WORD.into(), first.into()],
        program,
    })
}

/// What lies in a directory; nothing where there is none. A link counts as
/// what it leads to.
fn in_directory(directory: &Path) -> io::Result<Vec<(OsString, bool)>> {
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
            let is_directory = std::fs::metadata(entry.path()).is_ok_and(|about| about.is_dir());
            Ok((entry.file_name(), is_directory))
        })
        .collect()
}

/// The boxes of a run: whether this machine makes them, asked once, and the
/// command line of one.
#[derive(Debug)]
pub struct Boxes {
    /// The program `mimir`.
    program: PathBuf,
    bases: Bases,
    /// What is hidden has to be there before: a directory that is made later
    /// would be seen in every box that is older.
    make: Vec<PathBuf>,
    tried: OnceLock<Result<(), WhyNoBox>>,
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
        Self {
            program,
            bases: Bases::of(variable, crate::own_user()),
            make,
            tried: OnceLock::new(),
        }
    }

    /// Hides this socket of a tmux server as well.
    #[must_use]
    pub fn hiding_server(mut self, socket: PathBuf) -> Self {
        self.bases.tmux.push(socket);
        self
    }

    /// Whether this machine makes a box: tried once in a run, with every
    /// step, by the program that makes them. Waits for it, so not for the
    /// core's own task.
    pub fn can(&self) -> Result<(), WhyNoBox> {
        *self.tried.get_or_init(|| self.try_one())
    }

    /// The same if it was asked before, without waiting.
    pub fn known(&self) -> Option<Result<(), WhyNoBox>> {
        self.tried.get().copied()
    }

    fn try_one(&self) -> Result<(), WhyNoBox> {
        let mut command = std::process::Command::new(&self.program);
        command
            .arg(WORD)
            .args(self.places().ok_or(WhyNoBox::Unknown)?)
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
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(WhyNoBox::Unknown);
                }
            }
        };
        if status.success() {
            return Ok(());
        }
        let mut said = String::new();
        if let Some(stdout) = child.stdout.take() {
            let _ = io::Read::read_to_string(&mut io::Read::take(stdout, MOST_SAID), &mut said);
        }
        Err(why::why(&said, &why::Facts::of_this_machine()))
    }

    /// The command line that runs `program` in a box. Makes the directories
    /// that are to be hidden, where they are not there yet. `None` where a
    /// path is no text and cannot be handed on: there is no box then.
    pub fn command(&self, program: Vec<String>) -> Option<Vec<String>> {
        for directory in &self.make {
            // One that cannot be made is not made later either, or not by
            // this user.
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(directory);
        }
        let mut words = vec![self.program.to_str()?.to_owned(), WORD.to_owned()];
        words.extend(self.places()?);
        words.push(PROGRAM.to_owned());
        words.extend(program);
        Some(words)
    }

    /// The places of this run as switches.
    fn places(&self) -> Option<Vec<String>> {
        let mut words = Vec::new();
        for (switch, places) in [
            (ENTRIES, &self.bases.entries),
            (SETTINGS, &self.bases.settings),
            (STATE, &self.bases.state),
            (SOCKETS, &self.bases.sockets),
            (TMUX, &self.bases.tmux),
        ] {
            for place in places {
                words.push(switch.to_owned());
                words.push(place.to_str()?.to_owned());
            }
        }
        Some(words)
    }
}

/// Whether the command tmux says it started a pane with
/// (`#{pane_start_command}`) is one of [`Boxes::command`]: what the pane was
/// opened as, also after Mimir was started anew. Only for what tmux itself
/// hands out: what a process says of itself proves nothing. tmux puts words
/// with signs of a shell in quotes; a program at such a path is not
/// recognised, and the pane then counts as one without a box.
pub(crate) fn started_in_a_box(command: &str) -> bool {
    let mut words = command.split(' ');
    let program = words.next().map(Path::new).and_then(Path::file_name);
    program == Some(OsStr::new(NAME)) && words.next() == Some(WORD)
}

#[cfg(test)]
#[path = "pane_box/tests.rs"]
mod tests;
