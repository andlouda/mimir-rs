//! What this run was started with (`docs/SPEC.md`, "Womit dieser Lauf
//! gestartet wurde"; finding T5 of the audit of 25 December 2026).
//!
//! Mimir makes itself unreadable from outside (`mimir_core::harden`). That
//! does not keep code out that the user's account has the system load into
//! Mimir when it starts: a library named in `LD_PRELOAD` or `LD_AUDIT` or
//! found first through `LD_LIBRARY_PATH`, a
//! Vulkan layer described in a file below the home directory. A terminal
//! for the same user cannot close that; it narrows it and says it:
//!
//! - what the process was started with is read once, before anything else
//!   ([`StartEnvironment::read_now`]), from the kernel's copy of the
//!   environment and not from the one a library could have changed since;
//! - a run that was started with `LD_PRELOAD`, `LD_AUDIT` or
//!   `LD_LIBRARY_PATH`, or that could not find out, does not open the
//!   vault ([`VaultShut`]);
//! - the programs Mimir starts do not inherit `LD_PRELOAD`, `LD_AUDIT` and
//!   `LD_LIBRARY_PATH`, and Mimir's own window loads no implicit Vulkan
//!   layer and no layer the environment names ([`plan`]);
//! - the settings page lists the program, who owns it, the arguments, the
//!   variables that decide what is loaded and where things are kept, and
//!   the features of the build ([`StartedWith`], [`rows`]).
//!
//! None of this is a wall against code that already runs inside Mimir: such
//! code can change what Mimir sees of itself. It is a wall against the
//! quiet cases (a line in `~/.config/environment.d`, a wrapper in `PATH`)
//! and it makes the run say what it is.

use std::path::{Path, PathBuf};

use rust_i18n::t;

/// The variables that make the dynamic linker load code of the caller's
/// choice into a program. A run started with one of them does not open the
/// vault.
///
/// `LD_LIBRARY_PATH` is one of them (finding NT-M1 of the review of this
/// branch): a directory named there is searched first for every library
/// the program needs, before `main` and at every later `dlopen`, so a file
/// called `libxkbcommon.so.0` in it is loaded exactly as a library named
/// in `LD_PRELOAD` would be. Taking the variable out of Mimir's own
/// environment later does not undo that: the linker read it at the start.
pub const CODE_LOADERS: [&str; 3] = ["LD_PRELOAD", "LD_AUDIT", "LD_LIBRARY_PATH"];
/// The variables of the dynamic linker that the programs Mimir starts do
/// not inherit: the same three.
pub const NOT_INHERITED: [&str; 3] = CODE_LOADERS;
/// The variable that tells the Vulkan loader which layers not to load
/// (loader 1.3.234 and later; read in the loader on the development
/// machine, 1.3.239: `strings libvulkan.so.1`).
pub const VULKAN_LAYERS_DISABLE: &str = "VK_LOADER_LAYERS_DISABLE";
/// Its value for "no implicit layer": the layers that load without being
/// asked for, described in files below the home directory too.
pub const NO_IMPLICIT_LAYERS: &str = "~implicit~";
/// Its value for "no layer at all". A user who set that keeps it.
pub const NO_LAYERS: &str = "~all~";
/// The variables with which the environment asks the Vulkan loader for
/// layers or tells it where to look for them. Mimir's own window follows
/// none of them; the programs in the panes keep what the user set.
pub const VULKAN_LAYER_REQUESTS: [&str; 6] = [
    "VK_INSTANCE_LAYERS",
    "VK_LOADER_LAYERS_ENABLE",
    "VK_LAYER_PATH",
    "VK_ADD_LAYER_PATH",
    "VK_IMPLICIT_LAYER_PATH",
    "VK_ADD_IMPLICIT_LAYER_PATH",
];
/// The variables the settings page lists, set or not: what decides which
/// code is loaded, where Mimir keeps things, which display it uses and
/// which programs it finds.
pub const SHOWN: [&str; 24] = [
    "LD_PRELOAD",
    "LD_AUDIT",
    "LD_LIBRARY_PATH",
    "VK_LOADER_LAYERS_DISABLE",
    "VK_LOADER_LAYERS_ENABLE",
    "VK_INSTANCE_LAYERS",
    "VK_LAYER_PATH",
    "VK_ADD_LAYER_PATH",
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "GPUI_HEADLESS",
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "HOME",
    "XDG_DATA_HOME",
    "XDG_CONFIG_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "TMUX_TMPDIR",
    "PATH",
    "SHELL",
    "SSH_AUTH_SOCK",
    "LANG",
    "LC_ALL",
];
/// The most characters of a value the page shows. What is longer is cut,
/// and the row says so: a value is data and never the page.
pub const MAX_SHOWN_CHARS: usize = 400;

/// The file in which the kernel keeps the environment a process was
/// started with. A program that is not dumpable cannot read its own: it is
/// read before `mimir_core::harden::harden`.
const AT_START: &str = "/proc/self/environ";
/// The most bytes of it that are read. The kernel hands out a few
/// megabytes at most; what is longer than this is not an environment
/// Mimir can say anything about.
const MAX_BLOCK_BYTES: u64 = 4 << 20;

/// The environment this process was started with, as far as it is known.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StartEnvironment {
    /// Every variable, with its value, in the order they stood. A name or
    /// value that is no UTF-8 is shown with its other bytes replaced.
    variables: Vec<(String, String)>,
    /// Whether this is the kernel's copy. If not, nothing is known for
    /// sure about what the process was started with.
    known: bool,
}

impl StartEnvironment {
    /// Reads the kernel's copy of the environment of this process. Called
    /// on the first line of `main`, before the process makes itself not
    /// dumpable (after that the file is root's) and before any thread.
    pub fn read_now() -> Self {
        Self::read_from(Path::new(AT_START))
    }

    /// The same from a file of that form, for tests.
    pub fn read_from(path: &Path) -> Self {
        use std::io::Read as _;
        let mut block = Vec::new();
        let read = std::fs::File::open(path)
            .and_then(|file| file.take(MAX_BLOCK_BYTES + 1).read_to_end(&mut block));
        match read {
            Ok(_) if u64::try_from(block.len()).is_ok_and(|length| length <= MAX_BLOCK_BYTES) => {
                Self::from_block(&block)
            }
            _ => Self::default(),
        }
    }

    /// The environment from the form the kernel keeps it in: `NAME=value`,
    /// each ended by a zero byte.
    pub fn from_block(block: &[u8]) -> Self {
        let variables = block
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
            .filter_map(|entry| {
                let at = entry.iter().position(|byte| *byte == b'=')?;
                let (name, value) = entry.split_at(at);
                Some((
                    String::from_utf8_lossy(name).into_owned(),
                    String::from_utf8_lossy(value.get(1..)?).into_owned(),
                ))
            })
            .collect();
        Self {
            variables,
            known: true,
        }
    }

    /// Whether this is what the kernel says the process was started with.
    pub fn is_known(&self) -> bool {
        self.known
    }

    /// The value of a variable at the start; the first one of that name,
    /// as the C library reads it. Not for a decision about what was
    /// loaded: see [`Self::values`].
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values(name).first().copied()
    }

    /// Every value a name had at the start, in the order they stood. An
    /// environment may hold a name twice, and its readers do not agree on
    /// which one counts: `getenv` takes the first, the dynamic linker
    /// walks the whole block and the last one wins. A wrapper that starts
    /// Mimir with `LD_PRELOAD=` followed by `LD_PRELOAD=/home/u/x.so` gets
    /// its library loaded while the first value says "empty" (finding
    /// NT-M2 of the review of this branch). Whoever decides or shows
    /// something looks at all of them.
    pub fn values(&self, name: &str) -> Vec<&str> {
        self.variables
            .iter()
            .filter(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    /// Why the vault stays shut in this run, if it does: the process was
    /// started with a variable that loads code into it, or what it was
    /// started with is not known. An empty value loads nothing.
    pub fn vault_shut(&self) -> Option<VaultShut> {
        if !self.known {
            return Some(VaultShut::NotKnown);
        }
        let loaders: Vec<&'static str> = CODE_LOADERS
            .into_iter()
            // Any entry of the name that is not empty, wherever it stands.
            .filter(|name| self.values(name).iter().any(|value| !value.is_empty()))
            .collect();
        (!loaders.is_empty()).then_some(VaultShut::CodeLoaded(loaders))
    }
}

/// Why a run does not open the vault because of how it was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultShut {
    /// It was started with these variables set, each of which has the
    /// dynamic linker load code into Mimir before Mimir's first line.
    CodeLoaded(Vec<&'static str>),
    /// What it was started with could not be read. Not knowing is no
    /// reason to open.
    NotKnown,
}

impl VaultShut {
    /// The reason as the core keeps it for its refusal: fixed words in
    /// English, as every sentence of the core is.
    pub fn for_the_core(&self) -> String {
        match self {
            VaultShut::CodeLoaded(names) => format!(
                "this run was started with {}, which loads code into Mimir: the vault is not \
                 opened in such a run. Start Mimir without it",
                names.join(" and ")
            ),
            VaultShut::NotKnown => "what this run was started with could not be read \
                                    (/proc/self/environ): the vault is not opened in such a run"
                .to_owned(),
        }
    }

    /// The standing notice for the window, in the language of the user.
    pub fn notice(&self) -> String {
        match self {
            VaultShut::CodeLoaded(names) => t!(
                "notice.vault_shut_code_loaded",
                variables = names.join(", ")
            )
            .into_owned(),
            VaultShut::NotKnown => t!("notice.vault_shut_start_unknown").into_owned(),
        }
    }
}

/// What Mimir changes about environments because of how it was started.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// For this process, before its first thread and before the window: a
    /// variable with its new value, or `None` to take it away. Everything
    /// Mimir starts inherits this.
    pub own: Vec<(String, Option<String>)>,
    /// Where the programs Mimir starts differ from that again
    /// (`mimir_core::CoreOptions::environment`): what was changed for the
    /// window alone goes back to what the user had.
    pub for_programs: Vec<(String, Option<String>)>,
}

/// Decides what to change. `variable` looks up a variable of this process
/// as it is now.
///
/// - The variables of the dynamic linker in [`NOT_INHERITED`] are taken
///   away for good: nothing Mimir starts inherits them. A shell that needs
///   one sets it in its own start files.
/// - Mimir's own window loads no implicit Vulkan layer and follows no
///   request of the environment for a layer. The programs in the panes get
///   the user's own values back: what they draw with is theirs.
pub fn plan(variable: impl Fn(&str) -> Option<String>) -> Plan {
    let mut plan = Plan::default();
    for name in NOT_INHERITED {
        if variable(name).is_some() {
            plan.own.push((name.to_owned(), None));
        }
    }
    let disabled = variable(VULKAN_LAYERS_DISABLE);
    // Somebody who switched every layer off keeps that: it is the
    // stricter of the two.
    if disabled.as_deref() != Some(NO_LAYERS) {
        plan.own.push((
            VULKAN_LAYERS_DISABLE.to_owned(),
            Some(NO_IMPLICIT_LAYERS.to_owned()),
        ));
        plan.for_programs
            .push((VULKAN_LAYERS_DISABLE.to_owned(), disabled));
    }
    for name in VULKAN_LAYER_REQUESTS {
        if let Some(value) = variable(name) {
            plan.own.push((name.to_owned(), None));
            plan.for_programs.push((name.to_owned(), Some(value)));
        }
    }
    // Mimir never runs without a window (`crate::start_checks`): what GPUI
    // would take for "start headless" is not there for it. A program in a
    // pane that is a GPUI program keeps what the user set.
    if let Some(value) = variable(crate::start_checks::HEADLESS) {
        plan.own
            .push((crate::start_checks::HEADLESS.to_owned(), None));
        plan.for_programs
            .push((crate::start_checks::HEADLESS.to_owned(), Some(value)));
    }
    plan
}

/// Who owns the file of the program, as far as it matters to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// The user who runs it: every program of that account can replace it.
    Oneself(u32),
    /// The administrator.
    Root,
    /// Somebody else.
    Other(u32),
}

impl Owner {
    /// Who the owner with this number is for the user with that number.
    pub fn of(owner: u32, user: u32) -> Self {
        if owner == 0 {
            Owner::Root
        } else if owner == user {
            Owner::Oneself(owner)
        } else {
            Owner::Other(owner)
        }
    }
}

/// What the settings page says this run was started with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StartedWith {
    /// The file of the program, as the system names it.
    pub program: Option<PathBuf>,
    /// Who owns that file.
    pub owner: Option<Owner>,
    /// The arguments after the name of the program.
    pub arguments: Vec<String>,
    /// Each variable of [`SHOWN`] with every value it had at the start, in
    /// the order they stood: none where it was not set, more than one
    /// where the environment held the name more than once.
    pub environment: Vec<(&'static str, Vec<String>)>,
    /// Whether those values are the kernel's copy of the environment.
    pub environment_known: bool,
    /// The features this program was built with; none in a release
    /// program.
    pub features: Vec<&'static str>,
    /// Why the vault stays shut in this run because of how it was started.
    pub vault_shut: Option<VaultShut>,
    /// How the runs before this one ended ([`crate::run_mark`]), and why
    /// this run has no mark, if it has none. `None` in a run beside the one
    /// that keeps the window, which does not ask.
    pub last_end: Option<crate::run_mark::LastEnd>,
    /// The reports of crashes there were when this run began, in words
    /// (`crate::run_mark::reports_row`).
    pub crash_reports: Option<String>,
    pub no_mark: Option<String>,
}

/// How a build without the feature `hardware-key` is named, as cargo is told
/// to build it.
const WITHOUT_HARDWARE_KEY: &str = "--no-default-features";

/// What this program was built with beyond a release program, by the names
/// in `crates/mimir-ui/Cargo.toml`, and what it lacks of one.
pub fn features() -> Vec<&'static str> {
    let mut features = Vec::new();
    if cfg!(feature = "system-keyring") {
        features.push("system-keyring");
    }
    if cfg!(feature = "test-mode") {
        features.push("test-mode");
    }
    // In a release program by default, so what is said is that it is not in
    // this one: without it no hardware key opens the vault.
    if !cfg!(feature = "hardware-key") {
        features.push(WITHOUT_HARDWARE_KEY);
    }
    features
}

impl StartedWith {
    /// Puts together what the page shows. `program` is the file of the
    /// program with the numbers of its owner and of the user who runs it,
    /// `arguments` are the ones after the name of the program.
    pub fn gather(
        at_start: &StartEnvironment,
        program: Option<(PathBuf, Option<(u32, u32)>)>,
        arguments: Vec<String>,
    ) -> Self {
        let owner = program
            .as_ref()
            .and_then(|(_, numbers)| *numbers)
            .map(|(owner, user)| Owner::of(owner, user));
        Self {
            program: program.map(|(path, _)| path),
            owner,
            arguments,
            environment: SHOWN
                .into_iter()
                .map(|name| {
                    let values = at_start.values(name);
                    (name, values.into_iter().map(str::to_owned).collect())
                })
                .collect(),
            environment_known: at_start.is_known(),
            features: features(),
            vault_shut: at_start.vault_shut(),
            last_end: None,
            crash_reports: None,
            no_mark: None,
        }
    }
}

/// How a row of the section reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// A value.
    Plain,
    /// Nothing is there: it steps back.
    Absent,
    /// Something the user should see.
    Warning,
}

/// One row of the section: a name, what stands beside it, and how it
/// reads. Names of variables and their values are data; everything else is
/// a text of the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub value: String,
    pub standing: Standing,
}

/// A value as the page shows it: on one line, without control characters,
/// and cut where it is longer than [`MAX_SHOWN_CHARS`].
pub fn shown_value(value: &str) -> String {
    let clean: String = value
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_SHOWN_CHARS)
        .collect();
    if value
        .chars()
        .filter(|character| !character.is_control())
        .count()
        > MAX_SHOWN_CHARS
    {
        t!("settings.started_cut", value = clean).into_owned()
    } else {
        clean
    }
}

/// The rows of the section "What this run was started with", in the order
/// they are read: the program and its owner, the arguments, the features,
/// what follows for the vault, then the variables.
pub fn rows(started: &StartedWith) -> Vec<Row> {
    let row = |name: String, value: String, standing| Row {
        name,
        value,
        standing,
    };
    let text = |key: &str| t!(key).into_owned();
    let program = match &started.program {
        Some(path) => row(
            text("settings.started_program"),
            shown_value(&path.display().to_string()),
            Standing::Plain,
        ),
        None => row(
            text("settings.started_program"),
            text("settings.started_not_known"),
            Standing::Absent,
        ),
    };
    let owner = match started.owner {
        Some(Owner::Oneself(user)) => row(
            text("settings.started_owner"),
            t!("settings.started_owner_oneself", user = user).into_owned(),
            Standing::Plain,
        ),
        Some(Owner::Root) => row(
            text("settings.started_owner"),
            text("settings.started_owner_root"),
            Standing::Plain,
        ),
        Some(Owner::Other(user)) => row(
            text("settings.started_owner"),
            t!("settings.started_owner_other", user = user).into_owned(),
            Standing::Warning,
        ),
        None => row(
            text("settings.started_owner"),
            text("settings.started_not_known"),
            Standing::Absent,
        ),
    };
    let arguments = if started.arguments.is_empty() {
        row(
            text("settings.started_arguments"),
            text("settings.started_none"),
            Standing::Absent,
        )
    } else {
        let shown: Vec<String> = started
            .arguments
            .iter()
            .map(|argument| shown_value(argument))
            .collect();
        row(
            text("settings.started_arguments"),
            shown.join(" "),
            Standing::Plain,
        )
    };
    let features = if started.features.is_empty() {
        row(
            text("settings.started_features"),
            text("settings.started_features_none"),
            Standing::Absent,
        )
    } else {
        row(
            text("settings.started_features"),
            started.features.join(", "),
            // A program with test mode is no release program.
            if started.features.contains(&"test-mode") {
                Standing::Warning
            } else {
                Standing::Plain
            },
        )
    };
    let mut rows = vec![program, owner, arguments, features];
    match &started.vault_shut {
        Some(VaultShut::CodeLoaded(names)) => rows.push(row(
            text("settings.started_vault"),
            t!(
                "settings.started_vault_code_loaded",
                variables = names.join(", ")
            )
            .into_owned(),
            Standing::Warning,
        )),
        Some(VaultShut::NotKnown) => rows.push(row(
            text("settings.started_vault"),
            text("settings.started_vault_unknown"),
            Standing::Warning,
        )),
        None => {}
    }
    if let Some(end) = started.last_end {
        let standing = if end == crate::run_mark::LastEnd::Clean {
            Standing::Plain
        } else {
            Standing::Warning
        };
        rows.push(row(text("settings.last_end"), end.row(), standing));
    }
    if let Some(reports) = &started.crash_reports {
        rows.push(row(
            text("settings.crash_reports"),
            shown_value(reports),
            Standing::Plain,
        ));
    }
    if let Some(reason) = &started.no_mark {
        rows.push(row(
            text("settings.run_mark"),
            crate::run_mark::not_written_notice(&shown_value(reason)),
            Standing::Warning,
        ));
    }
    // What Mimir does about all this, and what it cannot do: said where
    // the facts stand.
    rows.push(row(
        text("settings.started_note_title"),
        text("settings.started_note"),
        Standing::Plain,
    ));
    if !started.environment_known {
        rows.push(row(
            text("settings.started_environment"),
            text("settings.started_environment_unknown"),
            Standing::Warning,
        ));
        return rows;
    }
    for (name, values) in &started.environment {
        let loads_code = NOT_INHERITED.contains(name) || VULKAN_LAYER_REQUESTS.contains(name);
        let shown = |value: &str| {
            if value.is_empty() {
                text("settings.started_empty")
            } else {
                shown_value(value)
            }
        };
        match values.as_slice() {
            [] => rows.push(row(
                (*name).to_owned(),
                text("settings.started_not_set"),
                Standing::Absent,
            )),
            [value] if value.is_empty() => {
                rows.push(row((*name).to_owned(), shown(value), Standing::Absent))
            }
            [value] => rows.push(row(
                (*name).to_owned(),
                shown(value),
                if loads_code {
                    Standing::Warning
                } else {
                    Standing::Plain
                },
            )),
            // The name stood more than once: every entry is shown, and
            // each stands out. Which of them a reader takes differs.
            several => {
                for (place, value) in several.iter().enumerate() {
                    rows.push(row(
                        (*name).to_owned(),
                        t!(
                            "settings.started_doubled",
                            place = place + 1,
                            of = several.len(),
                            value = shown(value)
                        )
                        .into_owned(),
                        Standing::Warning,
                    ));
                }
            }
        }
    }
    rows
}
