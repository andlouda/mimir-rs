//! How loaded a host is: the processors its system uses, its load average
//! over one minute, and its memory in use.
//!
//! Every host tells it the same way ([`crate::host::Host::load`]): a few
//! lines, as a fixed script on a host over SSH prints them and as this
//! machine puts them together from the same files.
//!
//! ```text
//! online 0-3                              /sys/devices/system/cpu/online
//! loadavg 2.43 1.90 1.20 3/412 12345      /proc/loadavg
//! MemTotal:       16000000 kB             /proc/meminfo, this line
//! MemAvailable:    7680000 kB             /proc/meminfo, this line
//! ```
//!
//! What a host says is data and is read strictly ([`load_in`]): a file the
//! host does not have leaves its part out (`online ` or `loadavg ` with
//! nothing after it, a memory line that is not there), and anything that
//! is not exactly as above makes the whole answer unknown.

use mimir_proto::{CpuLoad, HostLoad};

/// The most bytes of what a host tells about its load.
pub const MAX_LOAD_TOLD: usize = 512;
/// The most processors a host may say it uses.
pub const MAX_CPUS: u32 = 8192;
/// The most digits of a number of a processor in the list.
const MAX_CPU_DIGITS: usize = 5;
/// The most digits before the point of a load average.
const MAX_LOAD_DIGITS: usize = 6;
/// The most digits of the counts after the averages.
const MAX_COUNT_DIGITS: usize = 10;
/// The most digits of an amount of memory in kB.
const MAX_MEMORY_DIGITS: usize = 15;

/// The files a host reads for its load, in the order of the lines.
const ONLINE_FILE: &str = "/sys/devices/system/cpu/online";
const LOADAVG_FILE: &str = "/proc/loadavg";
const MEMINFO_FILE: &str = "/proc/meminfo";

/// The most bytes read of one of these files (as `head -c` in
/// [`LOAD_SCRIPT`]). Each is far shorter on any host there is; what is
/// longer is not read further and then is no answer.
const MAX_FILE_BYTES: u64 = 256;
/// The most bytes read of `/proc/meminfo`, which has some fifty lines.
const MAX_MEMINFO_BYTES: u64 = 16 << 10;

/// The script that tells the load of a host over SSH. It reads the three
/// files and writes nothing; it takes no argument. A file that is not
/// there leaves the name of its line with nothing after it.
pub(crate) const LOAD_SCRIPT: &str = r#"LC_ALL=C; export LC_ALL; printf 'online '; head -c 256 /sys/devices/system/cpu/online 2>/dev/null || echo; printf 'loadavg '; head -c 256 /proc/loadavg 2>/dev/null || echo; head -c 16384 /proc/meminfo 2>/dev/null | grep -E '^(MemTotal|MemAvailable):'; exit 0"#;

/// The lines this machine tells, put together from what it read of the
/// three files (`None` for a file it could not read), so that it is held
/// to the same rules as a host over SSH: `online` and `loadavg` with what
/// was read after them, and the two lines of `meminfo` that are asked for.
fn told_from(online: Option<&[u8]>, loadavg: Option<&[u8]>, meminfo: Option<&[u8]>) -> Vec<u8> {
    let mut told = Vec::new();
    for (name, read) in [(&b"online "[..], online), (&b"loadavg "[..], loadavg)] {
        told.extend_from_slice(name);
        match read {
            Some(read) => told.extend_from_slice(read),
            None => told.push(b'\n'),
        }
    }
    if let Some(meminfo) = meminfo {
        for line in meminfo.split(|byte| *byte == b'\n') {
            if line.starts_with(b"MemTotal:") || line.starts_with(b"MemAvailable:") {
                told.extend_from_slice(line);
                told.push(b'\n');
            }
        }
    }
    told
}

/// What this machine tells about its load, read from its own files: at
/// most [`MAX_FILE_BYTES`] of each (of `/proc/meminfo` at most
/// [`MAX_MEMINFO_BYTES`]); a file that cannot be read is not there.
pub(crate) fn told_here() -> Vec<u8> {
    let read = |path: &str, most: u64| -> Option<Vec<u8>> {
        use std::io::Read;
        let file = std::fs::File::open(path).ok()?;
        let mut read = Vec::new();
        file.take(most).read_to_end(&mut read).ok()?;
        Some(read)
    };
    let online = read(ONLINE_FILE, MAX_FILE_BYTES);
    let loadavg = read(LOADAVG_FILE, MAX_FILE_BYTES);
    let meminfo = read(MEMINFO_FILE, MAX_MEMINFO_BYTES);
    told_from(online.as_deref(), loadavg.as_deref(), meminfo.as_deref())
}

/// What a host told about its load. `None` if it told nothing it knows,
/// or anything that is not exactly as the module says: more than
/// [`MAX_LOAD_TOLD`] bytes, a byte other than printable ASCII and line
/// breaks, an empty line before the last, a line of another kind or one
/// kind twice, or a value out of its form or range.
pub fn load_in(told: &[u8]) -> Option<HostLoad> {
    if told.len() > MAX_LOAD_TOLD {
        return None;
    }
    if !told
        .iter()
        .all(|byte| *byte == b'\n' || (b' '..=b'~').contains(byte))
    {
        return None;
    }
    let text = std::str::from_utf8(told).ok()?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let mut online: Option<Option<&str>> = None;
    let mut loadavg: Option<Option<&str>> = None;
    let mut total: Option<&str> = None;
    let mut available: Option<&str> = None;
    if !text.is_empty() {
        for line in text.split('\n') {
            if let Some(value) = after_name(line, "online") {
                set_once(&mut online, value)?;
            } else if let Some(value) = after_name(line, "loadavg") {
                set_once(&mut loadavg, value)?;
            } else if let Some(value) = line.strip_prefix("MemTotal:") {
                set_once(&mut total, value)?;
            } else {
                // Any other line makes the whole answer unknown.
                let value = line.strip_prefix("MemAvailable:")?;
                set_once(&mut available, value)?;
            }
        }
    }
    let cpus = read_part(online.flatten(), cpus_in)?;
    let hundredths = read_part(loadavg.flatten(), load_hundredths)?;
    let total = read_part(total, kilobytes)?;
    let available = read_part(available, kilobytes)?;
    let memory_percent = match (total, available) {
        (Some(total), Some(available)) => Some(used_percent(total, available)?),
        _ => None,
    };
    let cpu = match (hundredths, cpus) {
        (Some(hundredths), Some(cpus)) => Some(CpuLoad { hundredths, cpus }),
        _ => None,
    };
    (cpu.is_some() || memory_percent.is_some()).then_some(HostLoad {
        cpu,
        memory_percent,
    })
}

/// A part of the answer: missing (`Some(None)`) if the host did not say
/// it, `None` if it said something that does not read.
fn read_part<T, U>(said: Option<T>, read: impl FnOnce(T) -> Option<U>) -> Option<Option<U>> {
    match said {
        Some(said) => read(said).map(Some),
        None => Some(None),
    }
}

/// The value of a line `name value`; `Some(None)` for the name alone or
/// with a space and nothing after it (the file was not there).
fn after_name<'a>(line: &'a str, name: &str) -> Option<Option<&'a str>> {
    let rest = line.strip_prefix(name)?;
    match rest {
        "" | " " => Some(None),
        _ => rest.strip_prefix(' ').map(Some),
    }
}

/// Keeps the value of a kind of line; `None` if the kind came before.
fn set_once<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(value);
    Some(())
}

/// A number of plain decimal digits, at least one and at most `most`.
fn digits(text: &str, most: usize) -> Option<u64> {
    if text.is_empty() || text.len() > most || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// How many processors a list of the kernel names (`0-3,6`): numbers and
/// ranges, ascending and apart, together 1 to [`MAX_CPUS`].
fn cpus_in(list: &str) -> Option<u32> {
    let mut count: u64 = 0;
    let mut after: Option<u64> = None;
    for item in list.split(',') {
        let (first, last) = match item.split_once('-') {
            Some((first, last)) => (
                digits(first, MAX_CPU_DIGITS)?,
                digits(last, MAX_CPU_DIGITS)?,
            ),
            None => {
                let only = digits(item, MAX_CPU_DIGITS)?;
                (only, only)
            }
        };
        if last < first || after.is_some_and(|after| first <= after) {
            return None;
        }
        after = Some(last);
        count += last - first + 1;
        if count > u64::from(MAX_CPUS) {
            return None;
        }
    }
    u32::try_from(count).ok().filter(|count| *count >= 1)
}

/// The first of the three load averages of a line of `/proc/loadavg`, in
/// hundredths. The line has its five fields with one space between them:
/// three averages (`2.43`), the running and all tasks (`3/412`), the last
/// process number.
fn load_hundredths(line: &str) -> Option<u32> {
    let fields: Vec<&str> = line.split(' ').collect();
    let [first, second, third, tasks, last] = fields.as_slice() else {
        return None;
    };
    let mut averages = [0u32; 3];
    for (average, field) in averages.iter_mut().zip([first, second, third]) {
        let (whole, part) = field.split_once('.')?;
        if part.len() != 2 {
            return None;
        }
        let whole = digits(whole, MAX_LOAD_DIGITS)?;
        let part = digits(part, 2)?;
        *average = u32::try_from(whole * 100 + part).ok()?;
    }
    let (running, all) = tasks.split_once('/')?;
    digits(running, MAX_COUNT_DIGITS)?;
    digits(all, MAX_COUNT_DIGITS)?;
    digits(last, MAX_COUNT_DIGITS)?;
    Some(averages[0])
}

/// An amount of memory of a line of `/proc/meminfo` after its name: at
/// least one space, the number, " kB".
fn kilobytes(value: &str) -> Option<u64> {
    let number = value.strip_suffix(" kB")?;
    let trimmed = number.trim_start_matches(' ');
    if trimmed.len() == number.len() {
        return None;
    }
    digits(trimmed, MAX_MEMORY_DIGITS)
}

/// The share of memory in use, in whole percent rounded down. `None` for a
/// total of nothing or more available than there is.
fn used_percent(total: u64, available: u64) -> Option<u8> {
    if total == 0 || available > total {
        return None;
    }
    // Both have at most 15 digits: a hundred times either fits.
    let percent = (total - available) * 100 / total;
    u8::try_from(percent).ok()
}

/// The panes of one host whose load is asked.
pub(crate) struct LoadOf {
    pub host: std::sync::Arc<dyn crate::host::Host>,
    pub panes: Vec<mimir_proto::PaneId>,
}

/// Finds what [`mimir_proto::Request::PaneLoads`] asks for: the load of
/// each host, asked once for all of its panes. The hosts are asked side by
/// side, each within `patience`; one that does not answer in time, cannot
/// say it or says nothing that reads is left out with all of its panes.
/// The answer comes in the order of the panes.
pub(crate) async fn loads(
    hosts: Vec<LoadOf>,
    patience: std::time::Duration,
) -> Vec<mimir_proto::PaneLoad> {
    let mut asking = tokio::task::JoinSet::new();
    for LoadOf { host, panes } in hosts {
        asking.spawn(async move {
            let load = tokio::time::timeout(patience, host.load()).await;
            (panes, load)
        });
    }
    let mut found = Vec::new();
    while let Some(answered) = asking.join_next().await {
        // In time, and without the task dying.
        if let Ok((panes, Ok(Ok(Some(load))))) = answered {
            found.extend(
                panes
                    .into_iter()
                    .map(|pane| mimir_proto::PaneLoad { pane, load }),
            );
        }
    }
    found.sort_by_key(|load| load.pane);
    found
}
