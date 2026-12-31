//! Variables of the environment that hand a program something to run
//! (`docs/SPEC.md`, "Automodus eines Panes", the fixed list; findings M1 and
//! L2 of the review of `cee393bc`): `GIT_SSH_COMMAND='…' git fetch`, `PAGER`,
//! `NODE_OPTIONS`.
//!
//! Set for one command their value is read as the command line it is, or
//! asked about where it names a file or options nobody read. Set in the shell
//! they stay, and what later commands do is not in their words
//! ([`super::lasting`]).

/// Variables whose value is a program or a command line.
const PROGRAMS: [&str; 16] = [
    "VISUAL",
    "FCEDIT",
    "LESSOPEN",
    "LESSCLOSE",
    "BROWSER",
    "GIT_SSH_COMMAND",
    "GIT_PROXY_COMMAND",
    "GIT_EXTERNAL_DIFF",
    "PROMPT_COMMAND",
    "RUSTC",
    "RUSTDOC",
    "RUSTFMT",
    "CARGO",
    "SHELL",
    "TERMINAL",
    "KUBECTL_EXTERNAL_DIFF",
];
/// The same by how they end (`GIT_PAGER`, `KUBE_EDITOR`, `SVN_SSH`,
/// `RUSTC_WRAPPER`).
const PROGRAM_ENDS: [&str; 6] = ["PAGER", "EDITOR", "_ASKPASS", "_WRAPPER", "_SSH", "_RSH"];

/// What names a program for one command, and is a name anybody gives a
/// variable of a script otherwise.
const FOR_ONE_COMMAND: [&str; 10] = [
    "CC", "CXX", "CPP", "LD", "AR", "AS", "NM", "RANLIB", "STRIP", "MAKE",
];
/// The same by how they end (`CARGO_TARGET_…_RUNNER`).
const FOR_ONE_COMMAND_ENDS: [&str; 6] = [
    "_COMMAND", "_CMD", "_RUNNER", "_LINKER", "_SHELL", "_PROGRAM",
];

/// Variables that name a file of settings, a directory of programs or
/// options for a program: what runs because of them stands somewhere else.
const LOADS: [&str; 17] = [
    "MANOPT",
    "GIT_EXEC_PATH",
    "GIT_TEMPLATE_DIR",
    "TAR_OPTIONS",
    "RIPGREP_CONFIG_PATH",
    "ZDOTDIR",
    "RUBYOPT",
    "RUBYLIB",
    "GCC_EXEC_PREFIX",
    "COMPILER_PATH",
    "GCONV_PATH",
    "WGETRC",
    "CURL_HOME",
    "OPENSSL_CONF",
    "OPENSSL_ENGINES",
    "OPENSSL_MODULES",
    "LESSKEYIN",
];
/// The same by how they begin. (`LD_PRELOAD` and its like, `PYTHON…` and
/// `PERL5…` are asked about everywhere, `super::super::environment`.)
const LOADS_BEGIN: [&str; 3] = ["GIT_CONFIG", "LD_", "DYLD_"];

/// Options for a program in a variable, most of them harmless: read for the
/// few that load code.
const OPTIONS: [&str; 16] = [
    "NODE_OPTIONS",
    "RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_BUILD_RUSTFLAGS",
    "LESS",
    "MORE",
    "MAKEFLAGS",
    "GNUMAKEFLAGS",
    "MFLAGS",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "JAVA_OPTS",
    "MAVEN_OPTS",
    "GRADLE_OPTS",
];

/// What a variable with this value hands to the program it is set for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Handed<'a> {
    Nothing,
    /// This command line.
    Line(&'a str),
    /// Something that does not stand here.
    Unread,
}

fn ends_in(name: &str, ends: &[&str]) -> bool {
    ends.iter().any(|end| name.ends_with(end))
}

/// Whether a variable of this name names a program, wherever it is set.
fn names_a_program(name: &str) -> bool {
    PROGRAMS.contains(&name)
        || ends_in(name, &PROGRAM_ENDS)
        || (name.starts_with("CARGO_") && ends_in(name, &FOR_ONE_COMMAND_ENDS))
}

fn loads(name: &str) -> bool {
    // It only leaves a file of settings out.
    name != "GIT_CONFIG_NOSYSTEM"
        && (LOADS.contains(&name) || LOADS_BEGIN.iter().any(|begin| name.starts_with(begin)))
}

/// Whether options in a variable of [`OPTIONS`] can have a program load or
/// run something. What is not known to be harmless can.
fn options_load(name: &str, value: &str) -> bool {
    let all = |harmless: &[&str]| {
        value
            .split_whitespace()
            .all(|word| harmless.iter().any(|begin| word.starts_with(begin)))
    };
    match name {
        "NODE_OPTIONS" => !all(&[
            "--max-",
            "--no-",
            "--trace-",
            "--enable-source-maps",
            "--unhandled-rejections",
            "--stack-size",
        ]),
        "MAKEFLAGS" | "GNUMAKEFLAGS" | "MFLAGS" => {
            let is_plain = |word: &str| {
                let letters = word.trim_start_matches('-');
                letters.starts_with('j') || letters.chars().all(|one| "ksinBrw".contains(one))
            };
            !value.split_whitespace().all(is_plain)
        }
        "LESS" | "MORE" => value.contains(['+', '!']),
        name if name.contains("RUST") => {
            value.contains("linker") || value.contains("codegen-backend")
        }
        // Java: an agent, a file of options, or a command for an error.
        _ => value.contains("agent") || value.contains('@') || value.contains("On"),
    }
}

/// What this variable with this value hands on.
pub(super) fn handed<'a>(name: &str, value: &'a str) -> Handed<'a> {
    let is_nothing = value.is_empty() || value == "/dev/null";
    if is_nothing {
        return Handed::Nothing;
    }
    if loads(name) || (OPTIONS.contains(&name) && options_load(name, value)) {
        return Handed::Unread;
    }
    let is_a_line = names_a_program(name)
        || FOR_ONE_COMMAND.contains(&name)
        || ends_in(name, &FOR_ONE_COMMAND_ENDS);
    if is_a_line {
        // `LESSOPEN="|-lesspipe %s"`
        return Handed::Line(value.trim_start_matches(['|', '-', ' ']));
    }
    Handed::Nothing
}

/// Whether a variable set to stay (`export NAME=…`, `read NAME`) gives later
/// commands something to run. `value`: `None` where it is not on the line.
pub(super) fn hands_on_later(name: &str, value: Option<&str>) -> bool {
    let is_empty = value.is_some_and(str::is_empty);
    if names_a_program(name) || loads(name) {
        return !is_empty;
    }
    OPTIONS.contains(&name) && value.is_none_or(|value| options_load(name, value))
}
