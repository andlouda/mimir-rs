//! What reaches another terminal, or the inside of another process
//! ([`super::Pattern::OtherTerminal`]; finding R5 of the seventh review;
//! `docs/SPEC.md`, "Was Stufen und isolierte Panes begrenzen").
//!
//! The level of a pane and its isolation bound what a client does through
//! Mimir's tools. A command that runs in one pane is a process of the user,
//! and the panes beside it belong to the same user: `tmux send-keys -t
//! pane-2 …` types into a pane that is isolated, `tmux capture-pane` reads
//! it, and so does a write to its terminal device or a look into its
//! processes. The judge had no word for any of it, so such a command could
//! count as simple and run under a rule or a switch of a pane.
//!
//! So every program and every path here asks, every time, and is never
//! simple; the socket of tmux is such a path, and code handed to an
//! interpreter on the line is looked through for the same names
//! ([`super::code`]). A net, not a wall: code in any language does the same
//! without one of these names (`TIOCSTI`, `ptrace`, a word put together, a
//! script in a file). The wall is another user, another host or a
//! container.

use super::{base_name, without_variables, Glob};
use super::{decode_escapes, expand_braces, extglob_as_braces, flatten, lex, ranges_as_wildcards};

/// Programs that hold, drive or read terminals of their own (terminal
/// multiplexers and what attaches to them), that move a process to another
/// terminal, that write onto the terminals of other sessions, or that type
/// into whatever window has the keyboard. Each asks with any arguments.
const TERMINAL_PROGRAMS: [&str; 25] = [
    // Multiplexers and detachers: a pane of Mimir may run in one.
    "tmux",
    "tmate",
    "screen",
    "zellij",
    "dtach",
    "abduco",
    "dvtm",
    // Taking a process, or its input, from another terminal.
    "reptyr",
    "retty",
    "injcode",
    "ttyecho",
    "neercs",
    // The consoles of the machine.
    "conspy",
    "openvt",
    "chvt",
    "deallocvt",
    // Onto the terminals of other sessions.
    "write",
    "wall",
    // Keys typed into the window that has the keyboard.
    "xdotool",
    "ydotool",
    "dotool",
    "wtype",
    "xte",
    "xvkbd",
    // The memory of another process.
    "gcore",
];

/// What a path below `/dev` is called where it is a terminal that is not
/// this command's own (`/dev/tty` is its own), the screen of a console, or
/// the keyboard: `pts` (and everything below it), `console`, `uinput`,
/// `input`, `char` (where systemd links every character device by its
/// numbers, `/dev/char/136:3` for `/dev/pts/3`), and `tty`, `vcs`, `vcsa`
/// and `vcsu` with a number.
const TERMINAL_DEVICES: [&str; 5] = ["pts", "console", "uinput", "input", "char"];
const NUMBERED_DEVICES: [&str; 4] = ["tty", "vcs", "vcsa", "vcsu"];

/// Those of [`TERMINAL_PROGRAMS`] that are everyday words of prose too.
pub(super) const PROSE_PROGRAMS: [&str; 3] = ["write", "wall", "screen"];

/// The files of a process under `/proc/<pid>` that are its open files (its
/// terminal among them), its memory, its environment (Mimir's variables,
/// and whatever secret a program was handed that way) or lead into its
/// directories.
pub(super) const PROCESS_FILES: [&str; 10] = [
    "fd",
    "fdinfo",
    "mem",
    "environ",
    "cwd",
    "root",
    "task",
    "map_files",
    "auxv",
    "pagemap",
];

/// Whether a name is one of [`TERMINAL_PROGRAMS`], also `byobu` in all its
/// names, and no everyday word ([`PROSE_PROGRAMS`]).
pub(super) fn is_named_plainly(name: &str) -> bool {
    (TERMINAL_PROGRAMS.contains(&name) && !PROSE_PROGRAMS.contains(&name))
        || name.starts_with("byobu")
}

/// Whether some word of a line, or the value it gives a variable, is such a
/// program ([`is_named_plainly`]). For a line whose program is not written
/// out (`$(command -v tmux) ls`, `T=tmux; $T ls`): it is asked about anyway,
/// and this says why.
pub(super) fn names_a_program(line: &str) -> bool {
    flatten(line)
        .iter()
        .flat_map(|segment| segment.words.iter())
        .any(|word| {
            let value = word.rsplit('=').next().unwrap_or(word);
            is_named_plainly(base_name(value))
        })
}

/// Whether a program with these arguments reaches another terminal or
/// another process: one of [`TERMINAL_PROGRAMS`] (also `byobu` in all its
/// names), the remote control of a terminal program (`kitty @ …`, `kitten
/// @ …`, `wezterm cli …`), a program that connects to the socket `$TMUX`
/// names (`socat - UNIX-CONNECT:${TMUX%%,*}`), or a debugger or tracer that
/// attaches to a process that runs (`gdb -p`, `gdb program 1234`, `lldb
/// --attach-pid`, `strace -p`). A debugger started on a program of its own
/// is none.
pub(super) fn drives_a_terminal(program: &str, arguments: &[String], flat: bool) -> bool {
    // Words of prose that are programs as well: in the reading that drops
    // every quote, the first word behind a `;` or a `|` inside a text is
    // taken for a program (`rg "tmux|screen" src`, `echo "build; then
    // write the file"`). These three count only where a shell would run
    // them: as it splits the line, and in a command line it is handed.
    if flat && PROSE_PROGRAMS.contains(&program) {
        return false;
    }
    if TERMINAL_PROGRAMS.contains(&program) || program.starts_with("byobu") {
        return true;
    }
    let short_with = |letter: char| {
        arguments.iter().any(|word| {
            word.len() > 1
                && word.starts_with('-')
                && !word.starts_with("--")
                && word[1..].contains(letter)
        })
    };
    match program {
        "kitty" | "kitten" => arguments.iter().any(|word| word.starts_with('@')),
        "wezterm" => arguments.iter().any(|word| word == "cli"),
        // The socket written out is a path ([`names_the_socket_of_tmux`]).
        "socat" | "nc" | "ncat" | "netcat" | "nc.openbsd" | "nc.traditional" => arguments
            .iter()
            .any(|word| word.contains("$TMUX") || word.contains("${TMUX")),
        // What stands behind `--args` or `--` are the arguments of the
        // program that is started: `gdb --args ./server 8080` attaches to
        // nothing.
        "gdb" | "cgdb" | "lldb" | "gdbserver" => arguments
            .iter()
            .take_while(|word| !matches!(word.as_str(), "--args" | "--"))
            .any(|word| {
                word.contains("attach")
                    || word.starts_with("--pid")
                    || word.starts_with("-pid")
                    || (word.starts_with("-p")
                        && word[2..].bytes().all(|byte| byte.is_ascii_digit()))
                    || (!word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit()))
            }),
        "strace" | "ltrace" => {
            short_with('p') || arguments.iter().any(|word| word.starts_with("--attach"))
        }
        // `ps e`, `ps eww`, `ps auxe`: the environment of every process it
        // lists, in the letters without a dash that come first.
        "ps" => arguments.first().is_some_and(|letters| {
            letters.contains('e') && letters.bytes().all(|byte| byte.is_ascii_alphabetic())
        }),
        _ => false,
    }
}

/// Whether a text names the terminal of another session or the inside of
/// another process in one of its words, in any reading: as it stands, with
/// escapes decoded, without its variables, quotes taken off, braces
/// written out and a glob taken for what it can stand for.
pub(super) fn names_another_terminal(text: &str) -> bool {
    let decoded = decode_escapes(text);
    let bare = without_variables(text);
    let both = without_variables(&decoded);
    let mut forms = vec![text];
    for form in [decoded.as_str(), bare.as_str(), both.as_str()] {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    forms.into_iter().any(|form| {
        let strict = lex(form);
        let flat = flatten(form);
        let mut words = strict
            .segments
            .iter()
            .chain(flat.iter())
            .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()));
        words.any(|word| path_reaches(word))
    })
}

/// Whether one word, or the path a file tool is given, names the terminal
/// of another session or the inside of another process.
pub(super) fn path_reaches(word: &str) -> bool {
    let word = ranges_as_wildcards(&extglob_as_braces(word));
    match expand_braces(&word) {
        Some(written) => written.iter().any(|written| written_reaches(written)),
        // More words than are written out: asked about as that.
        None => false,
    }
}

/// [`path_reaches`] for one word without braces: `/dev` or `/proc` at the
/// root of a path (a directory `dev` or `proc` of a project is not meant),
/// and below it what the lists name; or the socket of tmux.
fn written_reaches(word: &str) -> bool {
    components_reach(&plain_components(word))
}

/// Whether this part of a path is the root, or what stands in front of the
/// path in the same word (`of=/dev/pts/1`, `host:/proc/1/environ`).
fn at_root(before: &str) -> bool {
    before.is_empty() || before.ends_with(['=', ':', ','])
}

/// Whether the value of this variable stands in a part of a path: `$NAME`,
/// `${NAME}`, `of=$NAME`, or the beginning of `${NAME:-/tmp}`.
fn holds_variable(part: &str, name: &str) -> bool {
    part.split('$')
        .skip(1)
        .any(|rest| rest.trim_start_matches('{').starts_with(name))
}

/// Whether a path is the directory tmux keeps its sockets in, or something
/// in it: whoever writes there drives tmux without its program. tmux calls it
/// `tmux-<number of the user>` and makes it directly below `$TMUX_TMPDIR`,
/// else below `/tmp`; the usual value of that variable is the directory of
/// the login (`/run/user/<number>`). Only there: `fix/tmux-12` is a branch.
fn names_the_socket_of_tmux(components: &[&str]) -> bool {
    if components.len() > 1 && holds_variable(components[0], "TMUX_TMPDIR") {
        return true;
    }
    (1..components.len()).any(|at| {
        let holds_it = match &components[..at] {
            [variable] => holds_variable(variable, "XDG_RUNTIME_DIR"),
            [root, tmp] => at_root(root) && is_named("tmp", tmp),
            [root, run, user, number] => {
                at_root(root)
                    && is_named("run", run)
                    && is_named("user", user)
                    && super::named::stands_for_a_number(number)
            }
            _ => false,
        };
        holds_it && is_socket_directory(components[at], components.get(at + 1).copied())
    })
}

/// Whether a name is one of tmux's directory of sockets, or a glob that names
/// enough of it, or some of it and then the socket itself (`t*/default`).
fn is_socket_directory(name: &str, below: Option<&str>) -> bool {
    let is_written = name.strip_prefix("tmux-").is_some_and(|user| {
        // `$UID`, `$(id -u)`, or nothing where a variable was left out.
        user.starts_with(['$', '`']) || user.bytes().all(|byte| byte.is_ascii_digit())
    });
    let named = || Glob::of(name).and_then(|glob| glob.names_of("tmux-1000"));
    let wanted = match below {
        Some("default") => 1,
        _ => "tmux".len(),
    };
    is_written || named().is_some_and(|named| named >= wanted)
}

/// [`written_reaches`] for the parts of a path ([`plain_components`]).
pub(super) fn components_reach(components: &[&str]) -> bool {
    if names_the_socket_of_tmux(components) {
        return true;
    }
    (1..components.len()).any(|at| {
        if !at_root(components[at - 1]) {
            return false;
        }
        let below = &components[at + 1..];
        match below {
            [device, ..] if is_named("dev", components[at]) => is_terminal_device(device),
            [process, file, rest @ ..] if is_named("proc", components[at]) => {
                if matches!(*process, "self" | "thread-self" | "$$" | "${$}") {
                    // The root of one's own process is the root: what
                    // stands behind it is a path of its own
                    // (`/proc/self/root/proc/1234/environ`).
                    is_named("root", file) && {
                        let mut onward = vec![""];
                        onward.extend_from_slice(rest);
                        components_reach(&onward)
                    }
                } else {
                    PROCESS_FILES.iter().any(|name| is_named(name, file))
                }
            }
            _ => false,
        }
    })
}

/// The parts of a path as they count: without `.` and empty parts, and
/// with `..` taking the part before it away (`/proc/self/../1/environ`).
/// What stands in front of the path in the same word (`of=`, `host:`) is
/// cut off its first part.
pub(super) fn plain_components(path: &str) -> Vec<&str> {
    let mut components: Vec<&str> = Vec::new();
    for (index, component) in path.split('/').enumerate() {
        match component {
            // `..` takes the part before it away, but never the root, or
            // what stands for it in a word (`/../dev/pts/3` is
            // `/dev/pts/3`; finding J14 of the review of 24 December 2026).
            ".." => {
                let at_root = components.len() == 1
                    && (components[0].is_empty() || components[0].ends_with(['=', ':', ',']));
                if !at_root {
                    components.pop();
                }
            }
            "." => {}
            "" if index > 0 => {}
            other => components.push(other),
        }
    }
    components
}

/// Whether a part of a path is this name, or a glob that can stand for it
/// ([`super::named::stands_for`], the one question of every rule).
fn is_named(name: &str, component: &str) -> bool {
    super::named::stands_for(component, name)
}

/// Whether a name below `/dev` is one of [`TERMINAL_DEVICES`] or of
/// [`NUMBERED_DEVICES`] with its number, or a glob that can stand for one.
fn is_terminal_device(name: &str) -> bool {
    if TERMINAL_DEVICES.contains(&name) {
        return true;
    }
    let numbered = NUMBERED_DEVICES.iter().any(|device| {
        name.strip_prefix(*device).is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
    });
    if numbered {
        return true;
    }
    Glob::of(name).is_some_and(|glob| {
        TERMINAL_DEVICES
            .iter()
            .any(|device| glob.names_of(device).is_some())
            || NUMBERED_DEVICES.iter().any(|device| {
                // One number stands for all of them.
                glob.names_of(&format!("{device}1")).is_some()
            })
    })
}
