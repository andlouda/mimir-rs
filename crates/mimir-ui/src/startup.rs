//! What is decided before the window opens: the arguments, the settings
//! file, and whether the GPU or the CPU draws.

use std::path::{Path, PathBuf};

use mimir_core::instance::{self, AlreadyFixed, Instance, NotAName, SWITCH as INSTANCE};
use rust_i18n::t;
use serde::Deserialize;

use crate::install_files::{self, Task};
use crate::layout::Fixed;
use crate::theme::TextSize;

/// Who draws the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rendering {
    /// The GPU, unless it is known to draw wrongly.
    #[default]
    Auto,
    /// The CPU, through the software driver of Mesa.
    Software,
    Gpu,
}

/// The arguments of a start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// Which instance this run is ([`mimir_core::instance`]): from the
    /// switch alone, never from the environment.
    pub instance: Instance,
    /// Overrides the setting.
    pub rendering: Option<Rendering>,
    /// Test mode: the socket of the control interface.
    ///
    /// This field and the five below exist only in a program built with
    /// the feature `test-mode` (`docs/SPEC.md`, "Testmodus"). A release
    /// program has neither them nor their switches: there is nothing a
    /// changed start line could switch on.
    #[cfg(feature = "test-mode")]
    pub test_socket: Option<PathBuf>,
    /// Test mode: where on the screen the window opens, as far as the
    /// window system lets a program decide (X11 does, Wayland does not).
    #[cfg(feature = "test-mode")]
    pub test_position: Option<(u32, u32)>,
    /// Test mode: how wide and how high the window opens.
    #[cfg(feature = "test-mode")]
    pub test_size: Option<(u32, u32)>,
    /// Test mode: the configuration file `ssh` reads in the place of the
    /// user's own, so that a test touches nothing of the user's SSH files.
    /// It counts only together with the socket of a test
    /// ([`Options::ssh_config_of_a_test`]).
    #[cfg(feature = "test-mode")]
    pub test_ssh_config: Option<PathBuf>,
    /// Test mode: the program that gets the address of a link in the place of
    /// the user's browser. It counts only together with the socket of a test
    /// ([`Options::link_opener_of_a_test`]).
    #[cfg(feature = "test-mode")]
    pub test_link_opener: Option<PathBuf>,
    /// Test mode: the program may talk to the hardware key that is plugged
    /// in. Without it a run in test mode has no key.
    #[cfg(feature = "test-mode")]
    pub test_hardware_key: bool,
}

/// What a program built with test mode knows more (`docs/SPEC.md`,
/// "Testmodus").
#[cfg(feature = "test-mode")]
impl Options {
    /// Whether a test drives this run: it was started with the socket of
    /// one.
    pub fn is_driven_by_a_test(&self) -> bool {
        self.test_socket.is_some()
    }

    /// Whether this run may talk to the hardware key that is plugged in.
    ///
    /// A hardware key counts wrong PINs and locks for good. A run that a
    /// test drives therefore has no key to talk to, whatever is plugged
    /// in, unless the test asks for the real one by a switch of its own.
    pub fn reaches_hardware_key(&self) -> bool {
        self.test_socket.is_none() || self.test_hardware_key
    }

    /// What a test fixes about the window. The switches count in test mode
    /// only: without the socket of a test the window is the user's, opens
    /// as it was left and is remembered as it is. In test mode the window
    /// has a place even if the test names none, because a test has to know
    /// where the window is; its size may be left to what is remembered.
    pub fn fixed_window(&self) -> Fixed {
        if self.test_socket.is_none() {
            return Fixed::default();
        }
        Fixed {
            size: self.test_size,
            position: Some(self.test_position.unwrap_or((0, 0))),
        }
    }

    /// The configuration file `ssh` reads in the place of the user's own,
    /// in a run a test drives. Without the socket of a test the switch
    /// counts for nothing, like the two about the window (findings T4 and
    /// S1 of the audit of 25 December 2026: it used to count alone, and
    /// nothing in the window said so).
    pub fn ssh_config_of_a_test(&self) -> Option<&Path> {
        self.test_socket.as_ref()?;
        self.test_ssh_config.as_deref()
    }

    /// The program that gets the address of a link in a run a test drives;
    /// without one such a run opens none ([`crate::link_opener::Starts`]).
    pub fn link_opener_of_a_test(&self) -> Option<&Path> {
        self.test_socket.as_ref()?;
        self.test_link_opener.as_deref()
    }
}

/// The same questions in a program without test mode, which every release
/// program is: no test drives it, and nothing of a test counts.
#[cfg(not(feature = "test-mode"))]
impl Options {
    /// No test drives a program without test mode.
    pub fn is_driven_by_a_test(&self) -> bool {
        false
    }

    /// The hardware key that is plugged in is the user's to use.
    pub fn reaches_hardware_key(&self) -> bool {
        true
    }

    /// Nothing about the window is fixed: it is the user's.
    pub fn fixed_window(&self) -> Fixed {
        Fixed::default()
    }

    /// `ssh` reads the user's own configuration.
    pub fn ssh_config_of_a_test(&self) -> Option<&Path> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Run(Options),
    /// `mimir mcp`: no window, but the server an agent starts to reach the
    /// running Mimir: the instance named, else the one of its pane.
    /// `key_file` holds the key of the client (`mimir_core::client_keys`).
    /// The key itself never stands on the command line, which every program
    /// on the machine can read: there is no option for it.
    Mcp {
        instance: Option<Instance>,
        key_file: Option<PathBuf>,
    },
    /// `mimir install-files`: no window, but the part of
    /// `ci/install-local.sh` that touches files.
    InstallFiles(Task),
    Help,
    Version,
    /// `mimir --third-party`: no window, but the list of the packages the
    /// program is built from, with their licences.
    ThirdParty,
}

/// The word that makes the program the server for agents.
const MCP: &str = "mcp";
/// Its option that names the file with the key of the client.
pub const KEY_FILE: &str = "--key-file";
/// The word that makes the program the hands of the installation script.
const INSTALL_FILES: &str = "install-files";

/// The instance of this name. A name that is none is a wrong argument: the
/// run then does not start, least of all as the user's own Mimir.
fn instance_named(name: &str) -> Result<Instance, String> {
    Instance::named(name).map_err(|_| format!("{INSTANCE} {name}"))
}

/// Why a name in the environment is none of an instance, for the user: in
/// their language, not in the words the core has for its own code (finding
/// Q14 of the sixth review).
pub fn not_an_instance_name(_: &NotAName) -> String {
    t!(
        "cli.not_an_instance_name",
        variable = instance::VARIABLE,
        most = instance::MAX_NAME
    )
    .into_owned()
}

/// Why this process cannot become the instance that was asked for, for the
/// user.
pub fn instance_already_fixed(_: &AlreadyFixed) -> String {
    t!("cli.instance_already_fixed").into_owned()
}

/// Reads the arguments after the program name. The error is the argument
/// that is wrong, for the message to the user.
pub fn parse_arguments(arguments: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut options = Options::default();
    let mut command = None;
    let mut arguments = arguments.into_iter().peekable();
    // The word for the server for agents is the first one or it is wrong.
    // That server has no options but the instance and the file with its key;
    // only help may follow.
    if arguments.next_if(|first| first == MCP).is_some() {
        let mut instance = None;
        let mut key_file = None;
        while let Some(argument) = arguments.next() {
            if argument == "--help" || argument == "-h" {
                return Ok(Command::Help);
            }
            let (option, value) = match argument.split_once('=') {
                Some((option, value)) => (option, Some(value.to_owned())),
                None => (argument.as_str(), None),
            };
            if ![INSTANCE, KEY_FILE].contains(&option) {
                // What was given is not repeated whole: it may be a key
                // somebody put where none belongs.
                return Err(option.to_owned());
            }
            let value = match value {
                Some(value) => value,
                None => arguments.next().ok_or_else(|| option.to_owned())?,
            };
            if option == INSTANCE {
                instance = Some(instance_named(&value)?);
                continue;
            }
            // Where an agent starts the program is not known: a path from
            // there would name another file each time.
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err(option.to_owned());
            }
            key_file = Some(path);
        }
        return Ok(Command::Mcp { instance, key_file });
    }
    if arguments.next_if(|first| first == INSTALL_FILES).is_some() {
        return install_files::parse(arguments).map(Command::InstallFiles);
    }
    while let Some(argument) = arguments.next() {
        // `--name value` and `--name=value` are the same.
        let (name, mut value) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (argument.as_str(), None),
        };
        let mut value_of = |name: &str| {
            value
                .take()
                .or_else(|| arguments.next())
                .ok_or_else(|| name.to_owned())
        };
        match name {
            "--help" | "-h" => command = Some(Command::Help),
            "--version" => command = command.or(Some(Command::Version)),
            "--third-party" => command = command.or(Some(Command::ThirdParty)),
            "--render" => {
                let value = value_of(name)?;
                options.rendering = Some(match value.as_str() {
                    "auto" => Rendering::Auto,
                    "software" => Rendering::Software,
                    "gpu" => Rendering::Gpu,
                    _ => return Err(format!("--render {value}")),
                });
            }
            INSTANCE => options.instance = instance_named(&value_of(name)?)?,
            // The switches of the test mode are arms of this `match` only
            // in a program built with it. Without the feature there is no
            // such arm: the words fall to the last one and are wrong
            // arguments like any other (`tests/without_test_mode.rs`).
            #[cfg(feature = "test-mode")]
            "--test-socket" => options.test_socket = Some(PathBuf::from(value_of(name)?)),
            #[cfg(feature = "test-mode")]
            "--test-hardware-key" => options.test_hardware_key = true,
            #[cfg(feature = "test-mode")]
            "--test-ssh-config" => {
                options.test_ssh_config = Some(PathBuf::from(value_of(name)?));
            }
            #[cfg(feature = "test-mode")]
            "--test-link-opener" => {
                options.test_link_opener = Some(PathBuf::from(value_of(name)?));
            }
            #[cfg(feature = "test-mode")]
            "--test-position" => {
                let value = value_of(name)?;
                let position = value.split_once(',').and_then(|(x, y)| {
                    let plain = |number: &str| number.bytes().all(|byte| byte.is_ascii_digit());
                    (plain(x) && plain(y)).then(|| Some((x.parse().ok()?, y.parse().ok()?)))?
                });
                options.test_position =
                    Some(position.ok_or_else(|| format!("--test-position {value}"))?);
            }
            #[cfg(feature = "test-mode")]
            "--test-size" => {
                let value = value_of(name)?;
                let size = value.split_once(',').and_then(|(width, height)| {
                    let plain = |number: &str| number.bytes().all(|byte| byte.is_ascii_digit());
                    let both: Option<(u32, u32)> = (plain(width) && plain(height))
                        .then(|| Some((width.parse().ok()?, height.parse().ok()?)))?;
                    // A window without room is no window.
                    both.filter(|(width, height)| *width > 0 && *height > 0)
                });
                options.test_size = Some(size.ok_or_else(|| format!("--test-size {value}"))?);
            }
            _ => return Err(argument),
        }
    }
    Ok(command.unwrap_or(Command::Run(options)))
}

/// What keeps the program of a local pane alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Persistence {
    /// Nothing: the program ends with the pane and with Mimir.
    None,
    /// A tmux session on Mimir's own tmux server: the program goes on when
    /// Mimir is closed or ends by accident, and the next start shows it
    /// again. Without tmux on the machine this falls back to `None`.
    #[default]
    Tmux,
}

/// The settings file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub rendering: Rendering,
    pub persistence: Persistence,
    /// What the panes on this machine run in, where nobody asks for one pane
    /// alone (`docs/SPEC.md`, "Laufzeit eines Panes").
    pub pane_runtime: mimir_proto::PaneRuntime,
    /// How large the text is in the whole window.
    pub text_size: TextSize,
    /// Who draws the bar of the window (`docs/SPEC.md`, "Fensterleiste und
    /// Tabs der Agenten").
    pub window_bar: crate::window_bar::WindowBar,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    #[error("{path}: {reason}")]
    Invalid { path: PathBuf, reason: String },
    /// The file could not be written; it is as it was.
    #[error("{path}: {reason}")]
    Unwritten { path: PathBuf, reason: String },
}

/// The key of the text size in the settings file.
const TEXT_SIZE_KEY: &str = "text_size";

impl Settings {
    /// Reads the settings; a file that is not there means the defaults.
    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        let invalid = |reason: String| SettingsError::Invalid {
            path: path.to_owned(),
            reason,
        };
        match read_object(path)? {
            Some(object) => serde_json::from_value(serde_json::Value::Object(object))
                .map_err(|error| invalid(error.to_string())),
            None => Ok(Self::default()),
        }
    }

    /// Writes the text size into the settings file and leaves everything
    /// else in it as it was.
    ///
    /// The file is either the old one or the new one at every moment: the
    /// new one is written beside it, only for the user to read, and then
    /// takes its place. A file that is not valid settings now is not
    /// touched: what the user had in it would be lost. A file that is not
    /// there is made, with the text size alone in it.
    pub fn save_text_size(path: &Path, size: TextSize) -> Result<(), SettingsError> {
        let unwritten = |reason: String| SettingsError::Unwritten {
            path: path.to_owned(),
            reason,
        };
        let invalid = |error: serde_json::Error| SettingsError::Invalid {
            path: path.to_owned(),
            reason: error.to_string(),
        };
        let object = read_object(path)?.unwrap_or_default();
        // The file has to be valid settings as it stands, and what is
        // written has to be read back as valid settings.
        let mut content = serde_json::Value::Object(object);
        serde_json::from_value::<Settings>(content.clone()).map_err(invalid)?;
        if let serde_json::Value::Object(object) = &mut content {
            object.insert(
                TEXT_SIZE_KEY.to_owned(),
                serde_json::Value::from(u32::from(size)),
            );
        }
        serde_json::from_value::<Settings>(content.clone()).map_err(invalid)?;
        let mut text =
            serde_json::to_string_pretty(&content).map_err(|error| unwritten(error.to_string()))?;
        text.push('\n');
        // Only for the user to read and write, and never through a link
        // that is there already.
        mimir_core::whole_file::write(path, text.as_bytes())
            .map_err(|error| unwritten(error.to_string()))
    }
}

/// The settings file as a JSON object; `None` if there is no file.
fn read_object(
    path: &Path,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, SettingsError> {
    let invalid = |reason: String| SettingsError::Invalid {
        path: path.to_owned(),
        reason,
    };
    // Only a regular file of a settings file's size, asked of the open
    // file and never waited for (`layout::read_small`).
    let Some(bytes) = crate::layout::read_small(path, "a settings file").map_err(&invalid)? else {
        return Ok(None);
    };
    let content =
        String::from_utf8(bytes).map_err(|_| invalid(crate::layout::NOT_TEXT.to_owned()))?;
    // A list would pass for a struct whose fields all have defaults; the
    // file has to be an object.
    let value: serde_json::Value =
        serde_json::from_str(&content).map_err(|error| invalid(error.to_string()))?;
    match value {
        serde_json::Value::Object(object) => Ok(Some(object)),
        _ => Err(invalid("the settings are not a JSON object".to_owned())),
    }
}

/// The name of the settings file of before.
pub const SETTINGS_FILE: &str = "settings.json";

/// Where the settings file is, from the environment. `variable` looks up an
/// environment variable. Mimir in Rust has a directory of its own; the files
/// of the Go version in `mimir/` stay untouched.
pub fn settings_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(
        mimir_core::instance::current()
            .configuration(variable)?
            .join(SETTINGS_FILE),
    )
}

/// Where Mimir keeps its data as single entries (SSH profiles first): the
/// place the system has for the data of programs.
pub fn data_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    mimir_core::instance::current().data(variable)
}

/// Where the vault of secrets is: a directory of its own beside the one
/// of the entries, never inside it. Secrets are not entries, and whatever
/// walks the entries one day must not meet them.
pub fn vault_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    mimir_core::instance::current().vault(variable)
}

/// Where tmux puts the socket of Mimir's own server (`tmux -L mimir`) for
/// the user with this number.
pub fn tmux_socket(variable: impl Fn(&str) -> Option<String>, user: u32) -> PathBuf {
    mimir_core::instance::current().tmux_socket(variable, user)
}

/// What the machine offers for drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Graphics {
    /// The description file of Mesa's software driver for Vulkan.
    pub software_driver: Option<PathBuf>,
    /// The GPU is one that draws wrongly with GPUI (docs/PROBE-RESULTS.md,
    /// probe 1).
    pub gpu_draws_wrongly: bool,
}

/// The names Mesa gives the description file of a driver for each
/// architecture (`lvp_icd.<name>.json`), by the name Rust has for it.
const DRIVER_ARCHITECTURES: [(&str, &[&str]); 9] = [
    ("x86_64", &["x86_64"]),
    ("aarch64", &["aarch64"]),
    ("x86", &["i686", "i586", "i386"]),
    ("arm", &["armv7l", "armv8l", "armhf", "arm"]),
    ("riscv64", &["riscv64"]),
    ("powerpc64", &["ppc64le", "ppc64"]),
    ("s390x", &["s390x"]),
    ("loongarch64", &["loongarch64"]),
    ("mips64", &["mips64el", "mips64"]),
];

/// The description file of the software driver for a program of this
/// architecture, among the files of one directory (finding P7 of the audit
/// of 25 December 2026). A machine with drivers for two architectures has
/// two files (`lvp_icd.i686.json` beside `lvp_icd.x86_64.json` wherever
/// the 32-bit Mesa is installed, for Steam); the first by name used to
/// win, and a 64-bit program cannot load the 32-bit library it names.
///
/// The file that names this architecture wins. Without one, a file that
/// names no architecture at all, or one this list does not know, is taken;
/// a file that names another architecture never is.
fn driver_for(mut drivers: Vec<PathBuf>, architecture: &str) -> Option<PathBuf> {
    drivers.sort();
    let own: &[&str] = DRIVER_ARCHITECTURES
        .iter()
        .find(|(rust, _)| *rust == architecture)
        .map_or(&[], |(_, mesa)| *mesa);
    // The part between `lvp_icd.` and `.json`, if there is one.
    let named = |path: &PathBuf| {
        let name = path.file_name()?.to_str()?;
        let middle = name.strip_prefix("lvp_icd")?.strip_suffix(".json")?;
        Some(middle.strip_prefix('.').unwrap_or(middle).to_owned())
    };
    let is_own = |path: &PathBuf| {
        named(path).is_some_and(|name| name == architecture || own.contains(&name.as_str()))
    };
    let is_foreign = |path: &PathBuf| {
        named(path).is_some_and(|name| {
            DRIVER_ARCHITECTURES
                .iter()
                .any(|(_, mesa)| mesa.contains(&name.as_str()))
        })
    };
    let exact = drivers.iter().find(|path| is_own(path)).cloned();
    exact.or_else(|| drivers.into_iter().find(|path| !is_foreign(path)))
}

impl Graphics {
    /// Looks at the machine; `root` is `/` outside of tests.
    pub fn detect(root: &Path) -> Self {
        Self::detect_for(root, std::env::consts::ARCH)
    }

    /// The same for a program of the given architecture (by Rust's name
    /// for it, `std::env::consts::ARCH`), for tests.
    pub fn detect_for(root: &Path, architecture: &str) -> Self {
        // Where the Vulkan loader looks for driver descriptions.
        const DRIVER_DIRECTORIES: [&str; 3] = [
            "etc/vulkan/icd.d",
            "usr/local/share/vulkan/icd.d",
            "usr/share/vulkan/icd.d",
        ];
        let software_driver = DRIVER_DIRECTORIES.iter().find_map(|directory| {
            let drivers: Vec<PathBuf> = std::fs::read_dir(root.join(directory))
                .ok()?
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| {
                    let name = path.file_name().and_then(|name| name.to_str());
                    name.is_some_and(|name| name.starts_with("lvp_icd") && name.ends_with(".json"))
                })
                .collect();
            driver_for(drivers, architecture)
        });
        Self {
            software_driver,
            // The kernel driver of the Raspberry Pi's GPU.
            gpu_draws_wrongly: root.join("sys/module/v3d").is_dir(),
        }
    }
}

/// How the window is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderPath {
    Gpu,
    Software {
        driver: PathBuf,
    },
    /// The GPU, although it draws wrongly: the software driver is missing.
    /// The user has to be told.
    FaultyGpu,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RenderError {
    #[error("software rendering was asked for, but its driver is not installed")]
    NoSoftwareDriver,
}

pub fn choose_render_path(
    wanted: Rendering,
    graphics: &Graphics,
) -> Result<RenderPath, RenderError> {
    let software = || {
        graphics
            .software_driver
            .clone()
            .map(|driver| RenderPath::Software { driver })
    };
    match wanted {
        Rendering::Gpu => Ok(RenderPath::Gpu),
        Rendering::Software => software().ok_or(RenderError::NoSoftwareDriver),
        Rendering::Auto if graphics.gpu_draws_wrongly => {
            Ok(software().unwrap_or(RenderPath::FaultyGpu))
        }
        Rendering::Auto => Ok(RenderPath::Gpu),
    }
}
