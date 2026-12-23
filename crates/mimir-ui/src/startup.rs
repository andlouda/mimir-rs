//! What is decided before the window opens: the arguments, the settings
//! file, and whether the GPU or the CPU draws.

use std::path::{Path, PathBuf};

use mimir_core::instance::{Instance, SWITCH as INSTANCE};
use serde::Deserialize;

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
    pub test_socket: Option<PathBuf>,
    /// Test mode: where on the screen the window opens, as far as the
    /// window system lets a program decide (X11 does, Wayland does not).
    pub test_position: Option<(u32, u32)>,
    /// Test mode: how wide and how high the window opens.
    pub test_size: Option<(u32, u32)>,
    /// Test mode: the configuration file `ssh` reads in the place of the
    /// user's own, so that a test touches nothing of the user's SSH files.
    pub test_ssh_config: Option<PathBuf>,
    /// Test mode: the program may talk to the hardware key that is plugged
    /// in. Without it a run in test mode has no key.
    pub test_hardware_key: bool,
}

impl Options {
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Run(Options),
    /// `mimir mcp`: no window, but the server an agent starts to reach the
    /// running Mimir: the instance named, else the one of its pane.
    Mcp(Option<Instance>),
    Help,
    Version,
}

/// The word that makes the program the server for agents.
const MCP: &str = "mcp";

/// The instance of this name. A name that is none is a wrong argument: the
/// run then does not start, least of all as the user's own Mimir.
fn instance_named(name: &str) -> Result<Instance, String> {
    Instance::named(name).map_err(|_| format!("{INSTANCE} {name}"))
}

/// Reads the arguments after the program name. The error is the argument
/// that is wrong, for the message to the user.
pub fn parse_arguments(arguments: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut options = Options::default();
    let mut command = None;
    let mut arguments = arguments.into_iter().peekable();
    // The word for the server for agents is the first one or it is wrong.
    // That server has no options but the instance; only help may follow.
    if arguments.next_if(|first| first == MCP).is_some() {
        let mut instance = None;
        while let Some(argument) = arguments.next() {
            if argument == "--help" || argument == "-h" {
                return Ok(Command::Help);
            }
            let named = match argument.split_once('=') {
                Some((INSTANCE, name)) => Some(name.to_owned()),
                _ if argument == INSTANCE => {
                    Some(arguments.next().ok_or_else(|| argument.clone())?)
                }
                _ => None,
            };
            instance = Some(instance_named(&named.ok_or(argument)?)?);
        }
        return Ok(Command::Mcp(instance));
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
            "--test-socket" => options.test_socket = Some(PathBuf::from(value_of(name)?)),
            "--test-hardware-key" => options.test_hardware_key = true,
            "--test-ssh-config" => {
                options.test_ssh_config = Some(PathBuf::from(value_of(name)?));
            }
            "--test-position" => {
                let value = value_of(name)?;
                let position = value.split_once(',').and_then(|(x, y)| {
                    let plain = |number: &str| number.bytes().all(|byte| byte.is_ascii_digit());
                    (plain(x) && plain(y)).then(|| Some((x.parse().ok()?, y.parse().ok()?)))?
                });
                options.test_position =
                    Some(position.ok_or_else(|| format!("--test-position {value}"))?);
            }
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
    /// How large the text is in the whole window.
    pub text_size: TextSize,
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
        write_beside_then_rename(path, text.as_bytes())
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
    match std::fs::read_to_string(path) {
        Ok(content) => {
            // A list would pass for a struct whose fields all have
            // defaults; the file has to be an object.
            let value: serde_json::Value =
                serde_json::from_str(&content).map_err(|error| invalid(error.to_string()))?;
            match value {
                serde_json::Value::Object(object) => Ok(Some(object)),
                _ => Err(invalid("the settings are not a JSON object".to_owned())),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(invalid(error.to_string())),
    }
}

/// Writes a file so that it is either the old one or the new one: first
/// beside it, under the same name with `.new` behind it, only for the user
/// to read and write, then over it. The directory is made, only for the
/// user, if it is not there. Nothing is left beside the file.
fn write_beside_then_rename(path: &Path, content: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| std::io::Error::other("the settings file has no directory"))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let mut beside = path.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    // What an earlier run left there is not ours to trust: it goes, and the
    // new file is made afresh, never through a link.
    match std::fs::remove_file(&beside) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fn write_and_rename(
        beside: &Path,
        path: &Path,
        parent: &Path,
        content: &[u8],
    ) -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(beside)?;
        // The mode above is held back by the umask; this one is not.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.write_all(content)?;
        file.sync_all()?;
        std::fs::rename(beside, path)?;
        // The new name is in the directory for good.
        std::fs::File::open(parent)?.sync_all()
    }
    let written = write_and_rename(&beside, path, parent, content);
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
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
    let directory = variable("TMUX_TMPDIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    directory
        .join(format!("tmux-{user}"))
        .join(mimir_core::instance::current().tmux_server())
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

impl Graphics {
    /// Looks at the machine; `root` is `/` outside of tests.
    pub fn detect(root: &Path) -> Self {
        // Where the Vulkan loader looks for driver descriptions.
        const DRIVER_DIRECTORIES: [&str; 3] = [
            "etc/vulkan/icd.d",
            "usr/local/share/vulkan/icd.d",
            "usr/share/vulkan/icd.d",
        ];
        let software_driver = DRIVER_DIRECTORIES.iter().find_map(|directory| {
            let mut drivers: Vec<PathBuf> = std::fs::read_dir(root.join(directory))
                .ok()?
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| {
                    let name = path.file_name().and_then(|name| name.to_str());
                    name.is_some_and(|name| name.starts_with("lvp_icd") && name.ends_with(".json"))
                })
                .collect();
            drivers.sort();
            drivers.into_iter().next()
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
