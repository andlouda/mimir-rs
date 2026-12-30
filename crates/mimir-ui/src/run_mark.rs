//! Whether the runs before this one ended cleanly (`docs/SPEC.md`, "Ein Ende,
//! das nicht sauber war").
//!
//! Until 26 December 2026 a run that did not come to its end left a note. A
//! note that was not written read as a clean end: after a crash, a kill, a
//! power cut, or on a disk that was slow at that moment (one small write in
//! 700 took 4.7 seconds, `docs/PROBE-RESULTS.md`). So it is the other way
//! round: every run writes a mark before anybody can connect and before any
//! program starts in a pane, and takes it away as the last thing a clean end
//! does. A mark whose run is gone says that the end was not clean, and no
//! deadline can lose that.
//!
//! - **One mark for each run**, named by a random id, so that two runs beside
//!   each other never touch each other's.
//! - **A run that lives is not unclean:** the mark names the process by its
//!   number, when it began, and which start of the machine that was in. A
//!   number alone is given again.
//! - **What does not read counts as unclean.**
//! - **Nothing hangs on it but what the window says.** Rights, isolation,
//!   levels, sets and the record are written when they change and never look
//!   here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rust_i18n::t;
use serde::{Deserialize, Serialize};

/// The directory of the marks, in the state directory of the instance.
pub const DIRECTORY: &str = "runs";
/// The note a run before 26 December 2026 left after an unclean end. Read
/// once and taken away.
pub const NOTE_OF_BEFORE: &str = "end-missed";
const ENDING: &str = ".json";
/// A mark is far smaller; what is larger is none.
const MAX_BYTES: u64 = 4096;

/// What a mark holds. Nothing from a pane, a host or a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    /// The random id of the run, as in the name of the file.
    run: String,
    process: u32,
    /// When the process began, in ticks since the start of the machine.
    began: u64,
    /// The id of that start of the machine.
    boot: String,
}

/// The process of this number: when it began, while it runs.
fn began(process: u32) -> Option<u64> {
    let line = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    // The name of the program stands in brackets and may hold anything.
    let (_, behind) = line.rsplit_once(')')?;
    let mut fields = behind.split_whitespace();
    // Fields 3 and 22. One that ended and waits to be asked runs no more.
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

fn boot() -> Option<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(id.trim().to_owned())
}

impl Mark {
    fn of_this_run() -> io::Result<Self> {
        let untold = || io::Error::other("the system does not say when this process began");
        // The kernel names the process that asks: the window has no use for
        // `std::process` but to end (`mimir_core::spawn`).
        let own = fs::read_link("/proc/self")?;
        let number = own.to_str().and_then(|number| number.parse().ok());
        let process: u32 = number.ok_or_else(untold)?;
        Ok(Self {
            run: mimir_core::store::Store::new_id().map_err(io::Error::other)?,
            process,
            began: began(process).ok_or_else(untold)?,
            boot: boot().ok_or_else(untold)?,
        })
    }

    fn runs_still(&self) -> bool {
        boot().as_ref() == Some(&self.boot) && began(self.process) == Some(self.began)
    }

    /// `None` for a file that is no mark.
    fn read(file: &Path) -> Option<Self> {
        let bytes = mimir_core::plain_file::read(file, MAX_BYTES, false).ok()?;
        let mark: Self = serde_json::from_slice(&bytes).ok()?;
        (file.file_stem()?.to_str()? == mark.run).then_some(mark)
    }
}

/// How the runs before this one ended, as far as their marks say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LastEnd {
    /// No mark of a run that is gone.
    #[default]
    Clean,
    /// At least one run did not end cleanly, or its mark does not read.
    NotClean,
    /// The marks cannot be listed: nobody can say.
    Untold,
}

/// The mark of this run, on the disk until its end is clean.
#[derive(Debug)]
pub struct RunMark {
    file: PathBuf,
    run: String,
}

impl RunMark {
    /// Writes the mark of this run into `directory` and brings it to the
    /// disk.
    pub fn write(directory: &Path) -> io::Result<Self> {
        let mark = Mark::of_this_run()?;
        let file = directory.join(format!("{}{ENDING}", mark.run));
        let bytes = serde_json::to_vec(&mark).map_err(io::Error::other)?;
        mimir_core::whole_file::write(&file, &bytes)?;
        let run = mark.run;
        Ok(Self { file, run })
    }

    /// The random id of the run: the report of a crash carries it too
    /// (`mimir_core::crash_report`), so the next start knows whose it is.
    pub fn run(&self) -> &str {
        &self.run
    }

    /// The end was clean: the last thing a run does. Dropped without this,
    /// the mark stays and says that the end was not.
    pub fn ended_cleanly(self) {
        if fs::remove_file(&self.file).is_ok() {
            // Without this a power cut right after could bring it back: one
            // notice too many, never one too few.
            if let Some(directory) = self.file.parent() {
                let _ = fs::File::open(directory).and_then(|directory| directory.sync_all());
            }
        }
    }
}

/// What the marks of the runs before this one said, and the files that said
/// it.
#[derive(Debug, Default)]
#[must_use]
pub struct Before {
    pub end: LastEnd,
    files: Vec<PathBuf>,
    /// The report of a run that did not end cleanly, where it left one.
    report: Option<PathBuf>,
}

impl Before {
    /// Reads the marks and changes nothing. Asked before this run writes its
    /// own, and only by the run that keeps the window: another one beside it
    /// would say it where nobody looks for it.
    pub fn read(state: &Path) -> Self {
        let mut before = Self::default();
        let note = state.join(NOTE_OF_BEFORE);
        if fs::symlink_metadata(&note).is_ok() {
            before.unclean(note);
        }
        let found = match fs::read_dir(state.join(DIRECTORY)) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return before,
            Err(_) => return before.untold(),
        };
        for item in found {
            let Ok(item) = item else {
                return before.untold();
            };
            let file = item.path();
            // One that was being written when its run ended: nothing had
            // started yet.
            if file.extension().is_none_or(|ending| ending != "json") {
                continue;
            }
            if !Mark::read(&file).is_some_and(|mark| mark.runs_still()) {
                before.unclean(file);
            }
        }
        before
    }

    fn unclean(&mut self, file: PathBuf) {
        self.end = LastEnd::NotClean;
        let state = file.parent().and_then(Path::parent);
        let run = file.file_stem().and_then(|run| run.to_str());
        if let (Some(state), Some(run)) = (state, run) {
            let reports = state.join(mimir_core::crash_report::DIRECTORY);
            let report = mimir_core::crash_report::file_of(&reports, run);
            if fs::symlink_metadata(&report).is_ok_and(|data| data.is_file()) {
                self.report = Some(report);
            }
        }
        self.files.push(file);
    }

    fn untold(mut self) -> Self {
        self.end = LastEnd::Untold;
        self
    }

    /// What stays said in the window for the whole run: how it ended, and
    /// after an end that was not clean whether Mimir left a report of an error
    /// of its own, and where.
    pub fn notice(&self) -> Option<String> {
        let end = self.end.notice()?;
        if self.end != LastEnd::NotClean {
            return Some(end);
        }
        let report = match &self.report {
            Some(file) => t!("notice.end_report", file = file.display().to_string()),
            None => t!("notice.end_no_report"),
        };
        Some(format!("{end} {report}"))
    }

    /// The window that says it is open: what was read goes, so that each
    /// unclean end is said in one run. Not before: a start that fails would
    /// take the marks with it, and nobody would hear of them. What cannot be
    /// taken away is said again the next time.
    pub fn said(self) {
        for file in self.files {
            let _ = fs::remove_file(file);
        }
    }
}

impl LastEnd {
    /// What stays said in the window for the whole run.
    pub fn notice(self) -> Option<String> {
        match self {
            Self::Clean => None,
            Self::NotClean => Some(t!("notice.end_not_clean").into_owned()),
            Self::Untold => Some(t!("notice.end_untold").into_owned()),
        }
    }

    /// The same for the settings page, with whether this run has a mark.
    pub fn row(self) -> String {
        match self {
            Self::Clean => t!("settings.last_end_clean"),
            Self::NotClean => t!("settings.last_end_not_clean"),
            Self::Untold => t!("settings.last_end_untold"),
        }
        .into_owned()
    }
}

/// The reports of crashes there are, for the settings page: how many, and the
/// newest.
pub fn reports_row(directory: &Path) -> String {
    let reports = mimir_core::crash_report::reports(directory);
    match reports.first() {
        None => t!("settings.crash_reports_none").into_owned(),
        Some(newest) => t!(
            "settings.crash_reports_some",
            count = reports.len(),
            file = newest.display().to_string()
        )
        .into_owned(),
    }
}

/// What the window says for as long as it runs where this run could not write
/// its mark: Mimir starts all the same, and an unclean end of this run will
/// not be noticed.
pub fn not_written_notice(reason: &str) -> String {
    t!("notice.run_mark_not_written", reason = reason).into_owned()
}
