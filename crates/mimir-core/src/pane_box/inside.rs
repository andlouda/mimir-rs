//! The program of a pane behind its box, seen from outside (`docs/SPEC.md`,
//! "Wer ist wer"): the first process of the pane is `mimir box`, below it is
//! the first process inside, and below that the program somebody asks about
//! (whether its shell waits, where it works).

use crate::lineage::{takes_in_orphans, DELETED};

/// The device number of `/dev/pts/0`, as `stat` says it. The terminal of the
/// program is the first one in the box, so this is its number in every box.
const FIRST_TERMINAL: i64 = 136 << 8;

/// The program of a pane, and where its terminal is found by its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InPane {
    pub(crate) program: u32,
    /// Every box counts its terminals from 0, so `/dev/pts/0` of this machine
    /// is another one. The way leads through the **outer** process: no
    /// program inside can see it, attach to it or change its mounts, while a
    /// program can hang anything into a namespace of its own, a link to
    /// another terminal or a file system that never answers (finding B1).
    pub(crate) terminals: String,
}

/// What a line of `/proc/<pid>/stat` says that is needed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct One {
    number: u32,
    parent: u32,
    session: u32,
    terminal: i64,
}

impl One {
    /// The name of the program stands in brackets and may hold anything.
    fn read(stat: &str) -> Option<Self> {
        let number = stat.split_once(" (")?.0.parse().ok()?;
        // state, parent, group, session, terminal.
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(1);
        let parent = fields.next()?.parse().ok()?;
        let session = fields.nth(1)?.parse().ok()?;
        let terminal = fields.next()?.parse().ok()?;
        Some(Self {
            number,
            parent,
            session,
            terminal,
        })
    }
}

/// The program in the box `outer` is the outer process of. `None` while there
/// is none, or where nobody can say which it is.
///
/// Among the children of the first process inside are also those it took in.
/// The program is the one that leads the session of the first terminal: only
/// one process does.
fn program_below(
    outer: u32,
    processes: &[One],
    is_first_inside: impl Fn(u32) -> bool,
) -> Option<InPane> {
    let below = |parent: u32| processes.iter().filter(move |one| one.parent == parent);
    let first = below(outer).find(|one| is_first_inside(one.number))?;
    let mut leads = below(first.number)
        .filter(|one| one.session == one.number && one.terminal == FIRST_TERMINAL);
    let program = leads.next()?;
    leads.next().is_none().then(|| InPane {
        program: program.number,
        terminals: format!("/proc/{outer}/root/dev/pts"),
    })
}

/// Whether the box `outer` is the outer process of has no hand: nobody who
/// names the sender of a message between its programs (`docs/SPEC.md`, "Die
/// Hand in der Box"). The outer process has two children, the first process
/// inside and the hand. The hand is there before any program of the box is, so
/// it is missing only where a program runs already.
fn has_no_hand(
    outer: u32,
    processes: &[One],
    is_first_inside: impl Fn(u32) -> bool + Copy,
) -> bool {
    let mut below = processes.iter().filter(|one| one.parent == outer);
    program_below(outer, processes, is_first_inside).is_some()
        && below.all(|one| is_first_inside(one.number))
}

/// Which of these first processes of panes are boxes without a hand
/// ([`has_no_hand`]).
pub(crate) fn boxes_without_hand(first: &[u32]) -> Vec<u32> {
    let outer: Vec<u32> = first.iter().copied().filter(|one| is_outer(*one)).collect();
    if outer.is_empty() {
        return Vec::new();
    }
    let processes = every_process();
    let without = |one: &u32| has_no_hand(*one, &processes, is_first_inside);
    outer.into_iter().filter(without).collect()
}

/// Whether a process is the outer one of a box: this program, started as
/// one. Asked of the first process of a pane only.
fn is_outer(process: u32) -> bool {
    let Ok(program) = std::fs::read_link(format!("/proc/{process}/exe")) else {
        return false;
    };
    let program = program.to_string_lossy().into_owned();
    let program = program.strip_suffix(DELETED).unwrap_or(&program);
    let Ok(line) = std::fs::read(format!("/proc/{process}/cmdline")) else {
        return false;
    };
    program.rsplit('/').next() == Some(super::NAME) && is_a_box_by_its_words(&line)
}

/// Whether a process that connects is the outer one of a box and says for
/// nobody that it does: such a word counts for nobody (`crate::arrived`).
///
/// By what it was started as, and not by the file of its program: that one
/// may not be readable, or be another since an update. Asked of any process
/// of the user. **Its words decide** (finding L2: the name the kernel keeps is
/// that of the file, and a Mimir may lie under another one): the word `box`,
/// and behind it one of the switches only Mimir writes. They lie in the memory
/// of the process, which may not answer; then a process called `mimir` counts
/// as one, for a program that hides what it is speaks for nobody, and any
/// other is what it is. No program in a box can change what its outer process
/// was started as.
pub(crate) fn was_started_as_box(process: u32) -> bool {
    let Ok(stat) = std::fs::read(format!("/proc/{process}/stat")) else {
        return true;
    };
    let is_called_so = called(&String::from_utf8_lossy(&stat)) == Some(super::NAME);
    let words =
        crate::lineage::bounded(move || std::fs::read(format!("/proc/{process}/cmdline")).ok());
    match words.filter(|words| !words.is_empty()) {
        Some(words) if is_called_so => is_a_box_by_its_words(&words),
        Some(words) => is_a_box_by_its_words(&words) && has_a_switch_of_a_box(&words),
        None => is_called_so,
    }
}

/// Whether the word behind `box` is one Mimir writes there
/// ([`super::Boxes::command`]). Another program may have a word `box` of its
/// own.
fn has_a_switch_of_a_box(words: &[u8]) -> bool {
    let behind = words.split(|byte| *byte == 0).nth(2);
    let behind = behind.and_then(|word| std::str::from_utf8(word).ok());
    behind.is_some_and(|word| {
        word == super::PROGRAM || super::places_behind(&mut super::Bases::default(), word).is_some()
    })
}

/// The name of the program in a line of `stat`, which stands in brackets and
/// may hold anything.
fn called(stat: &str) -> Option<&str> {
    let (_, behind) = stat.split_once('(')?;
    Some(behind.rsplit_once(')')?.0)
}

fn is_a_box_by_its_words(words: &[u8]) -> bool {
    words.split(|byte| *byte == 0).nth(1) == Some(super::WORD.as_bytes())
}

/// The process to ask about where `process` is the first one of a pane: the
/// program in its box, or the process itself where it is no box. `None` for
/// a box whose program cannot be told: whoever asks gets no answer, and
/// never one about the box itself.
pub(crate) fn program_of_pane(process: u32) -> Option<InPane> {
    if !is_outer(process) {
        return Some(InPane {
            program: process,
            terminals: "/dev/pts".to_owned(),
        });
    }
    program_below(process, &every_process(), is_first_inside)
}

/// Every process of this machine; none where the system does not say.
fn every_process() -> Vec<One> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
        })
        .filter_map(|entry| std::fs::read(entry.path().join("stat")).ok())
        .filter_map(|stat| One::read(&String::from_utf8_lossy(&stat)))
        .collect()
}

/// Whether a process is the first one of a box.
fn is_first_inside(number: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{number}/status"))
        .ok()
        .and_then(|status| takes_in_orphans(&status))
        == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(number: u32, name: &str, parent: u32, session: u32, terminal: i64) -> One {
        let line = format!("{number} ({name}) S {parent} {number} {session} {terminal} -1 0 0");
        One::read(&line).expect("a line")
    }

    /// Fails if a process that was taken in is given out for the program, or
    /// one of another box.
    #[test]
    fn the_program_leads_the_session_of_the_first_terminal() {
        let first = FIRST_TERMINAL;
        let mut processes = vec![
            stat(10, "mimir", 1, 10, first + 4),
            stat(11, "mimir", 10, 11, 0),
            stat(12, "a) (b", 11, 12, first),
            // Started by the program and taken in: of its session, in a
            // session of its own, and one with another terminal.
            stat(13, "sleep", 11, 12, first),
            stat(14, "server", 11, 14, 0),
            stat(15, "script", 11, 15, first + 1),
            stat(20, "mimir", 1, 20, first + 5),
            stat(21, "mimir", 20, 21, 0),
            stat(22, "bash", 21, 22, first),
        ];
        let inside = |number| number == 11 || number == 21;
        // Finding B1: the terminals through the outer process, never through
        // the program, which hangs there whatever it likes.
        for (outer, program) in [(10, 12), (20, 22)] {
            let expected = InPane {
                program,
                terminals: format!("/proc/{outer}/root/dev/pts"),
            };
            assert_eq!(program_below(outer, &processes, inside), Some(expected));
        }
        assert_eq!(program_below(12, &processes, inside), None);
        // Not there yet, and two that cannot be told apart.
        assert_eq!(program_below(10, &processes[..2], inside), None);
        processes.push(stat(16, "x", 11, 16, first));
        assert_eq!(program_below(10, &processes, inside), None);
    }

    /// Fails if a box whose hand has ended is not told from one that has it,
    /// if one that is only just being built counts as one without (its program
    /// is not there yet), or if the hand is taken for the program.
    #[test]
    fn a_box_has_no_hand_where_only_its_first_process_is_left_beside_the_program() {
        let mut processes = vec![
            stat(10, "mimir", 1, 10, FIRST_TERMINAL + 4),
            stat(11, "mimir", 10, 11, 0),
        ];
        let inside = |number| number == 11;
        assert!(!has_no_hand(10, &processes, inside), "nothing runs yet");
        processes.push(stat(12, "mimir", 10, 12, 0));
        processes.push(stat(13, "bash", 11, 13, FIRST_TERMINAL));
        assert!(!has_no_hand(10, &processes, inside), "its hand is there");
        let program = program_below(10, &processes, inside).map(|pane| pane.program);
        assert_eq!(program, Some(13));
        processes.remove(2);
        assert!(has_no_hand(10, &processes, inside), "it is gone");
        // No box, and one that is gone.
        assert!(!has_no_hand(13, &processes, inside));
        assert!(boxes_without_hand(&[std::process::id(), u32::MAX]).is_empty());
    }

    /// Finding B1, in the whole core. Fails if a path leads through the root of
    /// a process at any other place: write `format!("/proc/{program}/root")`
    /// into `host.rs`.
    #[test]
    fn no_other_path_leads_through_the_root_of_a_process() {
        use mimir_testkit::sources::{production_sources, AtLeast};
        let floor = AtLeast {
            files: 90,
            bytes: 1_000_000,
        };
        let sources = production_sources(&["mimir-core"], floor);
        let through: Vec<&str> = sources
            .iter()
            .flat_map(|source| source.lines().map(|(_, line)| line))
            .filter(|line| line.contains("}/root"))
            .collect();
        assert_eq!(
            through,
            ["terminals: format!(\"/proc/{outer}/root/dev/pts\"),"]
        );
    }

    /// Fails if an outer process that says for nobody that it connects speaks
    /// for itself, or if `mimir mcp` or any other program counts as one.
    #[test]
    fn a_box_is_told_by_what_it_was_started_as() {
        assert_eq!(called("7 (mimir) S 1"), Some("mimir"));
        assert_eq!(called("7 (a) (b) S 1"), Some("a) (b"));
        assert_eq!(called("7 mimir S 1"), None);
        assert!(is_a_box_by_its_words(b"/usr/bin/mimir\0box\0--\0sh\0"));
        assert!(!is_a_box_by_its_words(b"/usr/bin/mimir\0mcp\0box\0"));
        assert!(!is_a_box_by_its_words(b"box\0"));
        for (words, is_one) in [
            (&b"/x/another-name\0box\0--entries\0/a\0--\0sh\0"[..], true),
            (b"/x/another-name\0box\0--\0sh\0", true),
            (b"/x/tar\0box\0file\0", false),
            (b"/x/tar\0box\0", false),
        ] {
            assert_eq!(has_a_switch_of_a_box(words), is_one, "{words:?}");
        }
        assert!(!was_started_as_box(std::process::id()));
        // One that is gone is nobody.
        assert!(was_started_as_box(u32::MAX));
    }

    /// Fails if a pane without a box is asked about another process.
    #[test]
    fn a_process_that_is_no_box_is_asked_about_itself() {
        let me = std::process::id();
        for number in [me, u32::MAX] {
            let pane = program_of_pane(number).unwrap();
            assert_eq!(pane.program, number);
            assert_eq!(pane.terminals, "/dev/pts");
        }
        assert_eq!(One::read("x"), None);
        assert_eq!(One::read("1 (x) S 0"), None);
    }
}
