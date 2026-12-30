//! Which process is which, and what it descends from, on this machine.
//!
//! The system gives the number of a process that has ended to a new one. A
//! number alone therefore names a process only for as long as somebody knows
//! that it runs: a token bound to the `ssh` of a login by its number would
//! let through whatever got that number after `ssh` had ended (finding
//! M13). So a process is named by its number and the moment it started
//! ([`ProcessId`]), and the steps of an ancestry are checked by those
//! moments as well: a parent never started after its child.
//!
//! Read from `/proc/<pid>/stat` (field 4, the parent, and field 22, the
//! start in clock ticks since boot). What cannot be read proves nothing.
//! `SO_PEERPIDFD` would name the peer of a socket without a number; it needs
//! Linux 6.5 and `unsafe` here, because no crate of Mimir's offers it. What
//! is left without it is the moment between a peer's `connect` and the
//! `accept` of Mimir, in which the peer would have to end and its number be
//! given to a process that descends from the right one.

use std::io::Read;

/// How many processes an ancestry may have.
pub(crate) const MAX_ANCESTRY: usize = 64;

/// The start of a process that could not be read: no process ever has it.
const UNREAD: u64 = u64::MAX;

/// A process of this machine: its number, and when it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcessId {
    pub(crate) number: u32,
    started: u64,
}

/// What the system says of the process that has a number right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    /// Its parent; 0 for the first process.
    pub(crate) parent: u32,
    /// Clock ticks since boot.
    pub(crate) started: u64,
}

impl ProcessId {
    /// The process that has this number now; `None` if it cannot be read.
    pub(crate) fn of(number: u32) -> Option<Self> {
        let started = seen_in_proc(number)?.started;
        Some(Self { number, started })
    }

    /// Whether the number is still this process's.
    pub(crate) fn still_runs(self) -> bool {
        Self::of(self.number) == Some(self)
    }

    /// A process of a made-up machine.
    #[cfg(test)]
    pub(crate) fn made(number: u32, started: u64) -> Self {
        Self { number, started }
    }

    /// The process with this number that started at another moment: what a
    /// number that was given again looks like.
    #[cfg(test)]
    pub(crate) fn an_earlier_one(self) -> Self {
        Self {
            started: self.started.wrapping_sub(1),
            ..self
        }
    }
}

/// `peer` and its ancestors, from it upwards to the first process of the
/// system, by `look` (what the system says of a number now, `None` if it
/// cannot be read).
///
/// `None`, which proves nothing, if `peer` cannot be read or is another
/// process by now, if the processes form a ring, if there are more than
/// [`MAX_ANCESTRY`] of them, or if a parent started after its child: then
/// the parent ended between two looks and its number is another's. A
/// process further up that cannot be read ends the ancestry where it is:
/// what was seen is still true.
pub(crate) fn ancestry(
    peer: ProcessId,
    mut look: impl FnMut(u32) -> Option<Seen>,
) -> Option<Vec<ProcessId>> {
    if peer.number == 0 {
        return None;
    }
    let mut seen = look(peer.number)?;
    if seen.started != peer.started {
        return None;
    }
    let mut chain = vec![peer];
    loop {
        let parent = seen.parent;
        if parent == 0 {
            return Some(chain);
        }
        if chain.iter().any(|known| known.number == parent) || chain.len() >= MAX_ANCESTRY {
            return None;
        }
        let Some(above) = look(parent) else {
            // Named, and equal to no process that was read.
            chain.push(ProcessId {
                number: parent,
                started: UNREAD,
            });
            return Some(chain);
        };
        if above.started > seen.started {
            return None;
        }
        chain.push(ProcessId {
            number: parent,
            started: above.started,
        });
        seen = above;
    }
}

/// The same, and `None` as well if a process further up could not be read.
/// For whoever has to know that something is **not** among the ancestors
/// (`crate::keyring_system`): an ancestry that ends in the dark says
/// nothing about that.
#[cfg(feature = "system-keyring")]
pub(crate) fn whole_ancestry(
    peer: ProcessId,
    look: impl FnMut(u32) -> Option<Seen>,
) -> Option<Vec<ProcessId>> {
    ancestry(peer, look).filter(|chain| chain.last().is_some_and(|first| first.started != UNREAD))
}

/// `peer` and its ancestors below these processes, neither of which is read
/// nor named; `None` wherever not all of that is known: whatever
/// [`ancestry`] refuses, and a process on the way up that cannot be read.
/// For whoever has to know that something is **not** among the ancestors.
///
/// The first process of the system and Mimir itself are such stops: with
/// `/proc` mounted `hidepid` they, and what is above them, are often not
/// readable.
pub(crate) fn ancestry_below(
    peer: ProcessId,
    stops: &[u32],
    mut look: impl FnMut(u32) -> Option<Seen>,
) -> Option<Vec<ProcessId>> {
    if stops.contains(&peer.number) {
        return Some(Vec::new());
    }
    let mut chain = ancestry(peer, |number| {
        if stops.contains(&number) {
            // The top, and older than every process below it.
            Some(Seen {
                parent: 0,
                started: 0,
            })
        } else {
            look(number)
        }
    })?;
    if chain.last().is_none_or(|top| top.started == UNREAD) {
        return None;
    }
    chain.retain(|process| !stops.contains(&process.number));
    Some(chain)
}

/// What `/proc/<pid>/stat` says of a process. `None` if it is gone or its
/// line does not read as one.
pub(crate) fn seen_in_proc(process: u32) -> Option<Seen> {
    let file = std::fs::File::open(format!("/proc/{process}/stat")).ok()?;
    let mut line = String::new();
    // A line of `stat` is a few hundred bytes.
    file.take(4096).read_to_string(&mut line).ok()?;
    let line = line.trim_end();
    let (found, parent) = crate::pane_mark::process_and_parent(line)?;
    let started = started_in(line)?;
    (found == process).then_some(Seen { parent, started })
}

/// What the system puts behind the path of a program whose file is gone or
/// was replaced since it started.
pub(crate) const DELETED: &str = " (deleted)";

/// The process that made a connection, by its number: read when the
/// connection is taken, before the number can be another's. `None` where the
/// system names none; that proves nothing. Whose process it is (`uid`) is
/// the caller's to ask.
///
/// A program in the box of a pane does not connect itself: the outer process
/// of its box makes the connection for it, with an address it has judged
/// (`mimir_box`, the guard), and the system then names the outer process as
/// the other end. The outer process says for whom it connected in the name it
/// gives the socket first, a name that is no file, which the system hands to
/// whoever takes the connection. That name counts only where all of this
/// holds, and otherwise the process the system names stands for itself:
///
/// - the name says the very process the system names as the other end;
/// - that process runs this program, by the file it was started from;
/// - the process it names descends from it.
///
/// No program in a box can write such a name itself: the guard connects no
/// socket that has a name already to anything Mimir let in. A program
/// outside a box is not this program, or is this program and writes only
/// what is true.
pub(crate) fn number_of_connection(
    stream: &tokio::net::UnixStream,
    peer: &tokio::net::unix::UCred,
) -> Option<u32> {
    let number = u32::try_from(peer.pid()?).ok().filter(|number| *number != 0)?;
    Some(vouched_for(stream, number).unwrap_or(number))
}

/// The same process, named by its number and its start.
pub(crate) fn of_connection(
    stream: &tokio::net::UnixStream,
    peer: &tokio::net::unix::UCred,
) -> Option<ProcessId> {
    ProcessId::of(number_of_connection(stream, peer)?)
}

/// The process the outer process of a box connected for, where the name of
/// the socket at the other end says so and may be believed.
fn vouched_for(stream: &tokio::net::UnixStream, outer: u32) -> Option<u32> {
    use std::os::fd::AsFd as _;
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::fs::MetadataExt as _;
    // A second descriptor of the same connection: closing it closes nothing.
    let again = stream.as_fd().try_clone_to_owned().ok()?;
    let name = std::os::unix::net::UnixStream::from(again).peer_addr().ok()?;
    let (by, process) = mimir_box::vouched_by(name.as_abstract_name()?)?;
    if by != outer {
        return None;
    }
    let file = |of: &str| std::fs::metadata(format!("/proc/{of}/exe")).ok();
    let (own, theirs) = (file("self")?, file(&outer.to_string())?);
    if (own.dev(), own.ino()) != (theirs.dev(), theirs.ino()) {
        return None;
    }
    let above = crate::peer_lineage::lineage(process)?;
    above
        .iter()
        .any(|one| one.number == outer)
        .then_some(process)
}

/// The process a client is, for the one at the other end of a connection:
/// itself, or, where that is `mimir mcp`, the one that started it, because
/// the adapter looks the same for every agent. `None` where that cannot be
/// proven.
///
/// `mimir mcp` protects its memory (`crate::harden`), and the system then
/// keeps the program of such a process from every other process of the user,
/// this one too (finding H1 of the review of 27 December 2026: the pin asked
/// for it, and every real adapter was refused). Its number, its start and
/// its parent stay readable. So a process that runs and whose program cannot
/// be read is taken for an adapter, as is one that can and is this very
/// program (`own`). Any process can make itself unreadable: what is said of
/// its parent is true, that it is Mimir is not proven.
///
/// The direct parent and none further up: there stand the programs that
/// started the agent, and beneath the agent everything it runs.
///
/// Nor a parent that is the first process of a process namespace, as the
/// box of a pane has one (`crate::pane_box`): every process there that loses
/// its parent becomes its child, so that it stands above an adapter says
/// nothing about who started it. In a box it is `mimir` itself, the same for
/// every pane.
pub(crate) fn speaker(process: ProcessId, own: Option<&std::path::Path>) -> Option<ProcessId> {
    let program = std::fs::read_link(format!("/proc/{}/exe", process.number));
    if !process.still_runs() {
        return None;
    }
    let whole = |path: &std::path::Path| {
        let text = path.to_string_lossy().into_owned();
        text.strip_suffix(DELETED).unwrap_or(&text).to_owned()
    };
    let speaks_for_itself = match (&program, own) {
        // An update may have replaced the file of either since it started;
        // the path still says which program it is.
        (Ok(program), Some(own)) => whole(program) != whole(own),
        (Ok(_), None) => true,
        (Err(_), _) => false,
    };
    if speaks_for_itself {
        return Some(process);
    }
    let parent = ancestry(process, seen_in_proc)?.get(1).copied()?;
    let status = std::fs::read_to_string(format!("/proc/{}/status", parent.number)).ok()?;
    (!takes_in_orphans(&status)? && parent.still_runs()).then_some(parent)
}

/// Whether the process of this `/proc/<pid>/status` is the first one of a
/// process namespace below the one it is read in: the line `NSpid` has its
/// number in each, the innermost last. `None` where the line is not there or
/// does not read.
pub(crate) fn takes_in_orphans(status: &str) -> Option<bool> {
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))?;
    let numbers: Vec<u32> = line
        .split_whitespace()
        .map(|number| number.parse().ok())
        .collect::<Option<_>>()?;
    let innermost = numbers.last()?;
    Some(numbers.len() > 1 && *innermost == 1)
}

/// The file a process was started from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProgramFile {
    pub(crate) path: std::path::PathBuf,
    pub(crate) device: u64,
    pub(crate) inode: u64,
}

/// How long a file may take that a program of the user names.
const FILE_PATIENCE: std::time::Duration = std::time::Duration::from_millis(500);
/// How many of those may hang at once. One more is not asked for at all.
const MOST_HANGING: usize = 8;

/// Does `work`, which follows a path a program of the user chose, and gives
/// up after [`FILE_PATIENCE`]: behind such a path can lie a file system of the
/// program's own that never answers, and the system lets nobody take back a
/// call into it (finding B2 of the review of 30 December 2026). The thread
/// that hangs is left behind; at most [`MOST_HANGING`] are. `None` for every
/// one of these: nothing is known then.
pub(crate) fn bounded<T: Send + 'static>(
    work: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    struct Place;
    impl Drop for Place {
        fn drop(&mut self) {
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let before = RUNNING.fetch_add(1, Ordering::SeqCst);
    let place = Place;
    if before >= MOST_HANGING {
        return None;
    }
    let (tells, told) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("asks-a-program".to_owned())
        .spawn(move || {
            let _place = place;
            let _ = tells.send(work());
        })
        .ok()?;
    told.recv_timeout(FILE_PATIENCE).ok().flatten()
}

/// The file this process runs right now: its path as the system names it,
/// and which file it is, asked through the process and not by the path, where
/// another file may stand by now. `None` if it cannot be read, is gone, if
/// the number is another process's, or if it does not answer in time.
pub(crate) fn program_file_of(process: ProcessId) -> Option<ProgramFile> {
    use std::os::unix::fs::MetadataExt as _;
    let exe = format!("/proc/{}/exe", process.number);
    let about = bounded(move || std::fs::metadata(exe).ok())?;
    let path = program_of(process)?;
    (!path.to_string_lossy().ends_with(DELETED)).then(|| ProgramFile {
        path,
        device: about.dev(),
        inode: about.ino(),
    })
}

/// The file itself, opened through the process.
pub(crate) fn open_program_of(process: ProcessId) -> Option<std::fs::File> {
    let exe = format!("/proc/{}/exe", process.number);
    let file = bounded(move || std::fs::File::open(exe).ok())?;
    process.still_runs().then_some(file)
}

/// The program a process runs, as the system names it (the link
/// `/proc/<pid>/exe`). `None` if it cannot be read, or if the number is
/// another process's by the time it was read.
fn program_of(process: ProcessId) -> Option<std::path::PathBuf> {
    let program = std::fs::read_link(format!("/proc/{}/exe", process.number)).ok()?;
    process.still_runs().then_some(program)
}

/// Whether each of these processes runs the program that `like` runs. What
/// cannot be read is not the same: it proves nothing. True for none.
///
/// For the places in a row of `ssh` that start each other
/// (`crate::askpass`, `crate::handed_key`): a shell that stayed between two
/// of them would shift every place behind it by one, and the secret of one
/// jump host could be asked for from the place of another.
pub(crate) fn each_runs_as(processes: &[ProcessId], like: ProcessId) -> bool {
    if processes.is_empty() {
        return true;
    }
    let Some(program) = program_of(like) else {
        return false;
    };
    processes
        .iter()
        .all(|process| program_of(*process).as_ref() == Some(&program))
}

/// Field 22 of a line of `stat`. The name of the program, field 2, stands in
/// brackets and may hold anything; the state behind it is field 3.
fn started_in(line: &str) -> Option<u64> {
    let (_, behind) = line.rsplit_once(')')?;
    let word = behind.split_whitespace().nth(22 - 3)?;
    if !word.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    word.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review of the patch for chains, S3. Fails where `each_runs_as` takes
    /// a process it cannot read, or one of another program, for the same.
    #[test]
    fn only_processes_of_the_same_program_count_as_a_row_of_it() {
        let me = ProcessId::of(std::process::id()).expect("this process");
        assert!(each_runs_as(&[], me));
        assert!(each_runs_as(&[me, me], me));
        let mut other = std::process::Command::new("/bin/sh")
            .args(["-c", "read -r rest"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("a shell");
        let shell = ProcessId::of(other.id()).expect("the shell");
        // The kernel lets the parent go on a moment before it puts the new
        // program in the place of the old one, and until then the child
        // still runs this one: 1213 of 20000 starts on the Pi. The question
        // is about the shell.
        let began = std::time::Instant::now();
        while program_of(shell) == program_of(me) {
            assert!(began.elapsed() < std::time::Duration::from_secs(10));
            std::thread::yield_now();
        }
        assert!(!each_runs_as(&[shell], me));
        assert!(!each_runs_as(&[me, shell], me));
        assert!(each_runs_as(&[shell], shell));
        // A number that is another process's by now, and one nobody has.
        assert!(!each_runs_as(&[me.an_earlier_one()], me));
        assert!(!each_runs_as(&[me], me.an_earlier_one()));
        assert!(!each_runs_as(&[ProcessId::made(u32::MAX, 1)], me));
        let _ = other.kill();
        let _ = other.wait();
    }

    /// The processes of a made-up machine: number, parent, start.
    fn machine(processes: &[(u32, u32, u64)]) -> impl FnMut(u32) -> Option<Seen> + '_ {
        move |number| {
            processes
                .iter()
                .find(|(known, _, _)| *known == number)
                .map(|(_, parent, started)| Seen {
                    parent: *parent,
                    started: *started,
                })
        }
    }

    fn process(number: u32, started: u64) -> ProcessId {
        ProcessId::made(number, started)
    }

    #[test]
    fn the_start_is_read_behind_a_name_that_may_hold_anything() {
        let rest = "S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 777 20 21";
        assert_eq!(started_in(&format!("40 (sh) {rest}")), Some(777));
        assert_eq!(started_in(&format!("40 (a) b) (c) {rest}")), Some(777));
        assert_eq!(started_in("40 (sh) S 1 2 3"), None);
        assert_eq!(started_in("40 sh S"), None);
        assert_eq!(
            started_in(&format!("40 (sh) {}", rest.replace("777", "-7"))),
            None
        );
    }

    #[test]
    fn an_ancestry_goes_up_to_the_first_process() {
        let processes = [(1, 0, 5), (600, 1, 100), (700, 600, 100), (800, 700, 250)];
        assert_eq!(
            ancestry(process(800, 250), machine(&processes)),
            Some(vec![
                process(800, 250),
                process(700, 100),
                process(600, 100),
                process(1, 5),
            ])
        );
    }

    /// Finding KR-M1: whether something is not among the ancestors is known
    /// only from an ancestry read to its end.
    ///
    /// Would fail if: `whole_ancestry` handed on an ancestry that ends at a
    /// process nobody could read.
    #[cfg(feature = "system-keyring")]
    #[test]
    fn an_ancestry_that_ends_in_the_dark_is_not_a_whole_one() {
        let whole = [(1, 0, 5), (700, 1, 100), (800, 700, 250)];
        assert!(whole_ancestry(process(800, 250), machine(&whole)).is_some());
        let dark = [(700, 1, 100), (800, 700, 250)];
        assert!(ancestry(process(800, 250), machine(&dark)).is_some());
        assert_eq!(whole_ancestry(process(800, 250), machine(&dark)), None);
    }

    /// What says that a program does not run inside an isolated pane
    /// (`crate::peer_lineage`). Fails if the way up is read beyond Mimir (700)
    /// or beyond process 1, neither of which has to be readable (finding
    /// IK-6), if a process on the way that cannot be read ends it quietly, or
    /// if a number that was given again is taken for the parent.
    #[test]
    fn what_is_below_mimir_is_known_as_a_whole_or_not_at_all() {
        let stops = [1, 700];
        let below =
            |peer: ProcessId, seen: &[(u32, u32, u64)]| ancestry_below(peer, &stops, machine(seen));
        // Neither 1 nor 700 can be read here.
        let processes = [(800, 700, 200), (950, 800, 300), (990, 1, 50)];
        assert_eq!(
            below(process(950, 300), &processes),
            Some(vec![process(950, 300), process(800, 200)])
        );
        assert_eq!(
            below(process(990, 50), &processes),
            Some(vec![process(990, 50)])
        );
        assert_eq!(below(process(700, 100), &processes), Some(Vec::new()));
        // The parent of 950 is gone, and one that is younger than its child.
        assert_eq!(below(process(950, 300), &[(950, 800, 300)]), None);
        let reused = [(800, 700, 900), (950, 800, 300)];
        assert_eq!(below(process(950, 300), &reused), None);
        // A ring, and a peer that is not there.
        let ring = [(20, 21, 5), (21, 20, 5)];
        assert_eq!(below(process(20, 5), &ring), None);
        assert_eq!(below(process(4242, 5), &ring), None);
    }

    /// Finding B2. Fails if whoever asks waits for a file that never answers.
    /// (One that hangs is enough here: the bound is shared by the program.)
    #[test]
    fn a_file_that_does_not_answer_is_waited_for_only_so_long() {
        assert_eq!(bounded(|| Some(7)), Some(7));
        assert_eq!(bounded(|| None::<u32>), None);
        let (_held, never) = std::sync::mpsc::channel::<u32>();
        let began = std::time::Instant::now();
        assert_eq!(bounded(move || never.recv().ok()), None);
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
    }

    /// Fails if the first process inside a box counts as whoever started an
    /// adapter, or if every process of a box does.
    #[test]
    fn who_takes_in_orphans_is_read_from_its_numbers() {
        let status =
            |numbers: &str| format!("Name:\tx) NSpid: 1\nPid:\t7\nNSpid:\t{numbers}\nVmRSS:\t1\n");
        assert_eq!(takes_in_orphans(&status("4711\t1")), Some(true));
        assert_eq!(takes_in_orphans(&status("4711\t12\t1")), Some(true));
        assert_eq!(takes_in_orphans(&status("4711\t2")), Some(false));
        assert_eq!(takes_in_orphans(&status("4711")), Some(false));
        // The first process of the system: read as before.
        assert_eq!(takes_in_orphans(&status("1")), Some(false));
        assert_eq!(takes_in_orphans(&status("")), None);
        assert_eq!(takes_in_orphans(&status("4711\tx")), None);
        assert_eq!(takes_in_orphans("Name:\tx\n"), None);
    }

    /// `docs/SPEC.md`, "Wer ist wer": the way up goes through both processes
    /// of a box, which are the program of Mimir (700 is Mimir itself), and a
    /// process that lost its parent does not leave it.
    ///
    /// Fails if the walk ends at a process because it is Mimir's program and
    /// not because it is this very process: then 810 would not be found.
    #[test]
    fn an_agent_in_a_box_is_found_below_the_first_process_of_its_pane() {
        // 810 `mimir box`, 811 the first one inside, 812 the agent, 813 its
        // adapter; 820 was orphaned and taken in by 811. 910 to 912 are the
        // box of another pane.
        let processes = [
            (700, 1, 100),
            (810, 700, 200),
            (811, 810, 210),
            (812, 811, 220),
            (813, 812, 230),
            (820, 811, 240),
            (910, 700, 300),
            (911, 910, 310),
            (912, 911, 320),
        ];
        let stops = [1, 700];
        let roots = |peer| {
            let line = ancestry_below(peer, &stops, machine(&processes)).expect("a whole line");
            let in_line = |root: u32| crate::peer_lineage::comes_from(&line, &[root]);
            (in_line(810), in_line(910))
        };
        assert_eq!(roots(process(813, 230)), (true, false));
        assert_eq!(roots(process(820, 240)), (true, false));
        assert_eq!(roots(process(912, 320)), (false, true));
    }

    /// Finding M13: the number of a process that ended was given to another
    /// one, and the ancestry went on through that one.
    #[test]
    fn a_number_that_was_given_again_proves_nothing() {
        // The parent, 700, ended after 800 was looked at, and a new process
        // got its number: it started after its supposed child.
        let parent_reused = [(1, 0, 5), (600, 1, 100), (700, 600, 900), (800, 700, 250)];
        assert_eq!(ancestry(process(800, 250), machine(&parent_reused)), None);
        // The one that connected has ended, and its number is another's.
        let peer_reused = [(1, 0, 5), (600, 1, 100), (800, 600, 900)];
        assert_eq!(ancestry(process(800, 250), machine(&peer_reused)), None);
    }

    #[test]
    fn a_process_is_known_by_its_number_and_its_start() {
        let me = ProcessId::of(std::process::id()).expect("this process can be read");
        assert!(me.still_runs());
        assert!(!me.an_earlier_one().still_runs());
        let chain = ancestry(me, seen_in_proc).expect("an ancestry");
        assert_eq!(chain[0], me);
        assert_eq!(ancestry(me.an_earlier_one(), seen_in_proc), None);

        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let known = ProcessId::of(child.id()).expect("the child can be read");
        assert!(ancestry(known, seen_in_proc).is_some_and(|chain| chain.contains(&me)));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!known.still_runs());
    }
}
