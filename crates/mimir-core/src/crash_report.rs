//! The report a panic leaves on the disk, for the user to read and to hand
//! over (`docs/SPEC.md`, "Der Fehlerbericht").
//!
//! What a panic prints ([`crate::panic_words`]) is gone where nobody reads
//! standard error: started from a menu, or in a terminal that was closed. So
//! the hook writes the same, and what it can say beyond it without saying what
//! the run was about, into a file of this run in the state directory.
//!
//! **Only what was fixed when the program was built, and the time:** the
//! version and the build, one of a fixed list of kinds ([`kind_of`]), the place
//! in the source, and the frames of the program itself, as an address in the
//! file of the program and as a name where it has one. Never the message of the
//! panic, which quotes the data at hand, nor the name of a thread, an address
//! of this run, a path of the user's or a command line.
//!
//! A panic inside a panic hook ends the process, also where the first one
//! would have been caught. So nothing here indexes, unwraps or slices, every
//! failure is passed over, and nothing of Mimir's locks is taken.
//!
//! What it cannot see: an end from outside (a signal, too little memory, a
//! fault inside a driver, a power cut). No code of Mimir runs then.

use std::backtrace::Backtrace;
use std::fmt::Write as _;
use std::fs;
use std::io::{Read, Write as _};
use std::ops::Range;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// The directory of the reports, in the state directory of the instance.
pub const DIRECTORY: &str = "crash-reports";
const ENDING: &str = "txt";
/// How many reports stay; the oldest go when a run begins.
pub const KEPT: usize = 10;
/// How many panics of one run are written: a part that fails again and again
/// does not fill the disk.
const MAX_PANICS: usize = 20;
const MAX_FRAMES: usize = 100;
const MAX_NAME: usize = 300;

/// What stands on top of every report. Not a text of the interface: whoever
/// repairs Mimir reads it, and it is the same in every language.
const HEAD: &str = "Mimir crash report\n\
    Written by Mimir itself when an internal error ended a part of it, or all of it.\n\
    Nothing in here comes from a pane, a host or an AI client: no terminal content, no keys,\n\
    no paths of your files, no command lines, and not the message of the error, which could quote them.\n";

struct Target {
    file: PathBuf,
    version: &'static str,
}

/// Where this run writes its report. Not set in the other modes of the
/// program and in tests: they print, and write nothing.
static TARGET: OnceLock<Target> = OnceLock::new();
static PANICS: AtomicUsize = AtomicUsize::new(0);

/// The report of the run with this id.
pub fn file_of(directory: &Path, run: &str) -> PathBuf {
    directory.join(format!("{run}.{ENDING}"))
}

/// From here on a panic of this process is written into `file` too. Nothing is
/// made before there is one.
pub fn write_to(file: PathBuf, version: &'static str) {
    let _ = TARGET.set(Target { file, version });
}

/// The reports there are, the newest first.
pub fn reports(directory: &Path) -> Vec<PathBuf> {
    let Ok(found) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut reports: Vec<(SystemTime, PathBuf)> = found
        .flatten()
        .filter(|item| {
            item.path()
                .extension()
                .is_some_and(|ending| ending == ENDING)
        })
        .filter_map(|item| {
            let data = item.metadata().ok()?;
            let changed = data.modified().ok()?;
            data.is_file().then(|| (changed, item.path()))
        })
        .collect();
    reports.sort();
    reports.into_iter().rev().map(|(_, file)| file).collect()
}

/// Takes away all but the newest [`KEPT`].
pub fn tidy(directory: &Path) {
    for old in reports(directory).into_iter().skip(KEPT) {
        let _ = fs::remove_file(old);
    }
}

/// Called by the panic hook, after it has printed.
pub(crate) fn note(info: &PanicHookInfo<'_>) {
    let Some(target) = TARGET.get() else {
        return;
    };
    let number = PANICS.fetch_add(1, Ordering::SeqCst).saturating_add(1);
    if number > MAX_PANICS {
        return;
    }
    let mut text = String::new();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |since| since.as_secs());
    let _ = writeln!(text, "\n== error {number} of this run, {}", utc(now));
    let said = info.payload_as_str().unwrap_or("");
    let _ = writeln!(text, "kind: {}", kind_of(said));
    if let Some(place) = info.location() {
        let (file, line, column) = (source(place.file()), place.line(), place.column());
        let _ = writeln!(text, "place: {file}:{line}:{column}");
    }
    let program = Program::of_this_process();
    text.push_str(&frames(
        &format!("{:#}", Backtrace::force_capture()),
        &program,
    ));
    let _ = append(target, &program, &text);
}

fn append(target: &Target, program: &Program, text: &str) -> std::io::Result<()> {
    if let Some(directory) = target.file.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
    }
    let mut whole = String::new();
    let mut options = fs::OpenOptions::new();
    options.append(true).mode(0o600);
    let mut file = match options.clone().create_new(true).open(&target.file) {
        Ok(file) => {
            whole.push_str(HEAD);
            let _ = writeln!(whole, "version: {}", target.version);
            let build = program.build.as_deref().unwrap_or("not known");
            let _ = writeln!(whole, "build: {build}");
            let _ = writeln!(whole, "machine: {}", std::env::consts::ARCH);
            file
        }
        // Another panic of this run made it.
        Err(_) => options.open(&target.file)?,
    };
    whole.push_str(text);
    file.write_all(whole.as_bytes())?;
    // The program may be about to end, and the machine with it.
    file.sync_data()
}

/// What kind of panic it was, from a fixed list: the words of Rust's own
/// messages that hold nothing of the data. The message itself goes nowhere.
fn kind_of(message: &str) -> &'static str {
    const BEGINS: [(&str, &str); 14] = [
        ("index out of bounds", "index out of bounds"),
        ("range ", "range outside of a slice"),
        ("slice index", "range outside of a slice"),
        ("byte index", "text cut at a wrong place"),
        ("start byte index", "text cut at a wrong place"),
        ("end byte index", "text cut at a wrong place"),
        ("called `Option::unwrap()`", "unwrap of nothing"),
        ("called `Result::unwrap", "unwrap of an error"),
        ("attempt to ", "arithmetic"),
        ("already borrowed", "borrowed twice"),
        ("already mutably borrowed", "borrowed twice"),
        ("RefCell already", "borrowed twice"),
        ("assertion ", "an assertion"),
        ("capacity overflow", "capacity overflow"),
    ];
    BEGINS
        .iter()
        .find(|(begins, _)| message.starts_with(begins))
        .map_or("other", |(_, kind)| kind)
}

/// A place in a source without what comes before it on the machine that built
/// the program: from the crate on for a source of Mimir or of a package, from
/// the library on for one of Rust's, else the name of the file alone.
fn source(file: &str) -> &str {
    if let Some((_, behind)) = file.split_once("/registry/src/") {
        // Behind the name of the registry.
        return behind
            .split_once('/')
            .map_or(behind, |(_, package)| package);
    }
    if file.starts_with("crates/") {
        return file;
    }
    for part in ["/crates/", "/library/"] {
        if let Some(at) = file.find(part) {
            return file.get(at.saturating_add(1)..).unwrap_or("not known");
        }
    }
    file.rsplit('/').next().unwrap_or("not known")
}

/// Where the program itself lies in the memory of this run, and which build
/// it is.
struct Program {
    /// The first address of its file. An address in a report counts from here:
    /// so it says nothing of this run, and tools for the file understand it.
    base: usize,
    parts: Vec<Range<usize>>,
    build: Option<String>,
}

impl Program {
    fn of_this_process() -> Self {
        let own = Self::of_this_process as *const () as usize;
        let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let mut program = Self::in_maps(&maps, own);
        program.build = build_id();
        program
    }

    /// The parts of the memory that belong to the same file as `own`.
    fn in_maps(maps: &str, own: usize) -> Self {
        let parse = |line: &str| -> Option<(Range<usize>, String)> {
            let mut fields = line.split_whitespace();
            let (from, to) = fields.next()?.split_once('-')?;
            let from = usize::from_str_radix(from, 16).ok()?;
            let to = usize::from_str_radix(to, 16).ok()?;
            // Behind the rights, the offset, the device and the inode.
            let file: Vec<&str> = fields.skip(4).collect();
            Some((from..to, file.join(" ")))
        };
        let lines: Vec<_> = maps.lines().filter_map(parse).collect();
        let file = lines.iter().find(|(part, _)| part.contains(&own));
        let file = file.map(|(_, file)| file.clone()).unwrap_or_default();
        let parts: Vec<Range<usize>> = lines
            .into_iter()
            .filter(|(_, of)| !file.is_empty() && *of == file)
            .map(|(part, _)| part)
            .collect();
        Self {
            base: parts.iter().map(|part| part.start).min().unwrap_or(0),
            parts,
            build: None,
        }
    }

    /// The place in the file of the program, or `None` for a library.
    fn place(&self, address: usize) -> Option<usize> {
        let inside = self.parts.iter().any(|part| part.contains(&address));
        inside.then(|| address.saturating_sub(self.base))
    }
}

/// The frames of a backtrace as the standard library writes it in full, that
/// belong to the program: address and name. The others are counted.
fn frames(backtrace: &str, program: &Program) -> String {
    let mut text = String::from("frames (address in the program, name if it has names):\n");
    let (mut outside, mut written) = (0_usize, 0_usize);
    // Whether the lines at hand belong to a frame of the program.
    let mut inside = false;
    for line in backtrace.lines() {
        let line = line.trim();
        let numbered = line
            .split_once(':')
            .filter(|(number, _)| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
        let mut address = None;
        let named = match numbered {
            Some((_, frame)) => {
                let (at, name) = frame.trim().split_once(" - ").unwrap_or((frame.trim(), ""));
                let at = at.trim().strip_prefix("0x").unwrap_or("");
                let at = usize::from_str_radix(at, 16).ok();
                address = at.and_then(|at| program.place(at));
                inside = address.is_some();
                if !inside {
                    outside = outside.saturating_add(1);
                }
                name
            }
            // A function built into the one before it.
            None => match line.strip_prefix("- ") {
                Some(name) => name,
                // A place in a source, or nothing this knows.
                None => continue,
            },
        };
        if !inside {
            continue;
        }
        written = written.saturating_add(1);
        if written > MAX_FRAMES {
            continue;
        }
        let name: String = named
            .chars()
            .filter(|c| c.is_ascii_graphic() || *c == ' ')
            .take(MAX_NAME)
            .collect();
        let _ = match address {
            Some(at) => writeln!(text, "  {at:#x} {name}"),
            None => writeln!(text, "    in {name}"),
        };
    }
    if written > MAX_FRAMES {
        let more = written.saturating_sub(MAX_FRAMES);
        let _ = writeln!(text, "  and {more} more");
    }
    let _ = writeln!(text, "  {outside} frames of libraries of the system");
    text
}

/// The number the linker gave this build (`readelf -n` shows it of a file).
fn build_id() -> Option<String> {
    let mut start = Vec::new();
    let program = fs::File::open("/proc/self/exe").ok()?;
    program.take(16 * 1024).read_to_end(&mut start).ok()?;
    build_id_in(&start)
}

/// Looks for the note of the build: 4 bytes of the length of its name, 20 of
/// its content, its type 3, the name "GNU" and the content. It stands right
/// behind the head of the file.
fn build_id_in(start: &[u8]) -> Option<String> {
    const NOTE: [u8; 16] = *b"\x04\0\0\0\x14\0\0\0\x03\0\0\0GNU\0";
    let at = start.windows(NOTE.len()).position(|part| part == NOTE)?;
    let from = at.checked_add(NOTE.len())?;
    let id = start.get(from..from.checked_add(20)?)?;
    let mut text = String::new();
    for byte in id {
        let _ = write!(text, "{byte:02x}");
    }
    Some(text)
}

/// These seconds since 1970 as a date and a time, in UTC.
fn utc(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Days since 1 March of the year 0, in eras of 400 years.
    let days = days.saturating_add(719_468);
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day.saturating_sub(365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day.saturating_sub((153 * month + 2) / 5) + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    let year = year + era.saturating_mul(400) + next;
    let (hour, minute, second) = (rest / 3_600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "MARKER-51c7-shown-by-a-pane";

    #[test]
    fn a_kind_is_one_of_the_list_and_never_the_message() {
        for (message, kind) in [
            ("index out of bounds: the len is 3 but the index is 7", "index out of bounds"),
            ("called `Result::unwrap()` on an `Err` value: \"MARKER-51c7-shown-by-a-pane\"", "unwrap of an error"),
            ("end byte index 4 is not a char boundary; it is inside 'é' of MARKER-51c7-shown-by-a-pane", "text cut at a wrong place"),
            (DATA, "other"),
            ("", "other"),
        ] {
            assert_eq!(kind_of(message), kind);
            assert!(!kind_of(message).contains(DATA));
        }
    }

    #[test]
    fn a_place_in_a_source_names_no_directory_of_whoever_built_it() {
        for (file, said) in [
            (
                "crates/mimir-core/src/core.rs",
                "crates/mimir-core/src/core.rs",
            ),
            (
                "/home/someone/mimir/crates/mimir-ui/src/main.rs",
                "crates/mimir-ui/src/main.rs",
            ),
            (
                "/home/someone/.cargo/registry/src/index.crates.io-1949cf8c/gpui-0.3.0/src/app.rs",
                "gpui-0.3.0/src/app.rs",
            ),
            (
                "/rustc/abc/library/core/src/option.rs",
                "library/core/src/option.rs",
            ),
            ("/home/someone/else.rs", "else.rs"),
        ] {
            assert_eq!(source(file), said);
        }
    }

    #[test]
    fn only_frames_of_the_program_are_written_and_as_places_in_its_file() {
        let maps = "\
5500000000-5500010000 r--p 00000000 08:01 11 /home/some one/mimir
5500010000-5500020000 r-xp 00010000 08:01 11 /home/some one/mimir
7f00000000-7f00010000 r-xp 00000000 08:01 12 /usr/lib/libc.so.6
7f10000000-7f10010000 rw-p 00000000 00:00 0
";
        let program = Program::in_maps(maps, 0x55_0001_0010);
        let backtrace = "   0:     0x5500010100 - mimir_core::one::two
                               at /home/someone/secret/one.rs:12:5
                         - mimir_core::built_in
   1:     0x7f00000100 - __libc_start_main
                         - <unknown>
   2:     0x5500010200 - <unknown>
";
        let said = frames(backtrace, &program);
        assert_eq!(
            said,
            "frames (address in the program, name if it has names):
  0x10100 mimir_core::one::two
    in mimir_core::built_in
  0x10200 <unknown>
  1 frames of libraries of the system
"
        );
        // Without the map nothing is taken for the program.
        let nothing = Program::in_maps("", 0x55_0001_0010);
        assert!(!frames(backtrace, &nothing).contains("0x"));
    }

    #[test]
    fn the_time_is_the_one_everybody_reads() {
        for (seconds, said) in [
            (0, "1970-01-01 00:00:00 UTC"),
            (951_782_400, "2000-02-29 00:00:00 UTC"),
            (1_798_761_599, "2026-12-31 23:59:59 UTC"),
            (1_798_761_600, "2027-01-01 00:00:00 UTC"),
        ] {
            assert_eq!(utc(seconds), said);
        }
        // A clock that is far off ends nothing.
        let _ = utc(u64::MAX);
    }

    #[test]
    fn the_build_is_read_from_the_head_of_the_program() {
        let id = build_id().expect("the linker numbers a build");
        assert_eq!(id.len(), 40);
        assert_eq!(build_id_in(b"\x7fELF and nothing"), None);
        assert_eq!(
            build_id_in(b"\x04\0\0\0\x14\0\0\0\x03\0\0\0GNU\0short"),
            None
        );
    }

    #[test]
    fn the_newest_reports_stay() {
        let place = tempfile::tempdir().unwrap();
        for number in 0..KEPT + 3 {
            let file = file_of(place.path(), &format!("{number:02}"));
            fs::write(&file, "a report").unwrap();
            let when = UNIX_EPOCH + std::time::Duration::from_secs(1_000 + number as u64);
            fs::File::open(&file).unwrap().set_modified(when).unwrap();
        }
        fs::write(place.path().join("something else"), "").unwrap();
        tidy(place.path());
        let left = reports(place.path());
        assert_eq!(left.len(), KEPT);
        assert_eq!(left.first(), Some(&file_of(place.path(), "12")));
        assert_eq!(left.last(), Some(&file_of(place.path(), "03")));
        assert!(place.path().join("something else").exists());
        assert!(reports(&place.path().join("nowhere")).is_empty());
    }
}
