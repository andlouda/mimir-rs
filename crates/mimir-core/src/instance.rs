//! Which Mimir this process is, and the one place that names what belongs
//! to it (`docs/SPEC.md`, "Instanzen").
//!
//! The user's Mimir (production) and a Mimir under development must not
//! share anything: no entry, no vault, no record, no socket, no tmux
//! server, no hook on a host. Every directory, socket directory and server
//! name therefore comes from an [`Instance`]; no other source file spells
//! them (`tests/instance.rs` reads the sources and fails if one does).
//!
//! - Without a name it is production, with the paths Mimir always had.
//! - With a name (`mimir --instance dev`) everything carries it:
//!   `mimir-rs-dev` in each of the user's directories, `mimir-dev` for
//!   tmux, `~/.mimir-rs-dev` on hosts.
//!
//! A process is one instance from its start to its end: [`use_instance`]
//! once, before anything asks for a path. Whoever asks first without it
//! fixes production, and a later [`use_instance`] fails, so that no run is
//! half the one and half the other.
//!
//! The window takes the name from its start switch alone. What a pane's
//! environment says ([`VARIABLE`]) counts only for `mimir mcp`, which has
//! to reach the Mimir that started its pane.

use std::ffi::OsStr;
use std::fmt;
use std::path::PathBuf;
use std::sync::OnceLock;

/// What the directories of production are called: the judge knows them too.
use mimir_judge::names::DIRECTORY;

/// The variable that tells a program in a pane which instance the pane is
/// of. A pane of production has none.
pub const VARIABLE: &str = "MIMIR_INSTANCE";
/// The start switch with the name.
pub const SWITCH: &str = "--instance";
/// The longest name: it is part of the paths of sockets, which are short.
pub const MAX_NAME: usize = 16;

/// What production's tmux server is called, and what its secrets in the
/// system's keyring carry.
const SHORT: &str = "mimir";
/// Parts no name may have: `mimir-rs-record` and `mimir-rs-vault` are
/// directories of production beside its data, `mimir-rs-install` is where
/// the installation keeps its manifest. An instance of such a name, or of
/// one that holds such a part (`dev-vault`), would share a directory with
/// another one.
const RESERVED: [&str; 3] = ["record", "vault", "install"];

/// What production is known by to the desktop, and what its desktop entry,
/// icon and description are called (`ci/install-local.sh`).
pub const APP_ID: &str = "io.github.andlouda.Mimir";
/// The directory in the user's data where the installation keeps its
/// manifest. There is one installation, whichever instance runs;
/// `ci/install-local.sh` spells the same name.
pub const INSTALLATION: &str = "mimir-rs-install";

/// The directory below `/tmp` that stands in for `XDG_RUNTIME_DIR` where a
/// login has none (`mimir-ui`, `start_checks`): one for each user, for
/// every instance, which keep their own directories in it as in the real one.
pub fn runtime_fallback(user: u32) -> String {
    mimir_judge::names::fallback_directory(user)
}

/// Where the installation of this user is written down.
pub fn installation(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(user_data(variable)?.join(INSTALLATION))
}

/// One Mimir among those of this user: production, or one with a name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Instance {
    name: Option<String>,
}

/// A text that is no name of an instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAName;

impl fmt::Display for NotAName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "the name of an instance is 1 to {MAX_NAME} characters of a-z, 0-9 and single \
             dashes, begins with a letter, does not end with a dash and has none of the parts \
             record, vault and install"
        )
    }
}

impl std::error::Error for NotAName {}

/// This process already works as another instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlreadyFixed;

impl fmt::Display for AlreadyFixed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("this process already works as another instance")
    }
}

impl std::error::Error for AlreadyFixed {}

static CURRENT: OnceLock<Instance> = OnceLock::new();

/// Makes this process that instance, for good. Fails if something has asked
/// for the instance before and got another one.
pub fn use_instance(instance: Instance) -> Result<(), AlreadyFixed> {
    if CURRENT.get_or_init(|| instance.clone()) == &instance {
        Ok(())
    } else {
        Err(AlreadyFixed)
    }
}

/// The instance this process is. Production, and for good, if nothing said
/// otherwise before.
pub fn current() -> &'static Instance {
    CURRENT.get_or_init(Instance::default)
}

impl Instance {
    /// The user's own Mimir, with the paths it always had.
    pub const PRODUCTION: Self = Self { name: None };

    /// The instance of this name. The name becomes part of file names, of
    /// words of a shell on a host and of the name of a tmux server: nothing
    /// but plain characters gets through, and nothing is made to fit.
    pub fn named(name: &str) -> Result<Self, NotAName> {
        let plain = (1..=MAX_NAME).contains(&name.len())
            && name.starts_with(|first: char| first.is_ascii_lowercase())
            && name.split('-').all(|part| {
                !part.is_empty()
                    && !RESERVED.contains(&part)
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            });
        if plain {
            Ok(Self {
                name: Some(name.to_owned()),
            })
        } else {
            Err(NotAName)
        }
    }

    /// The instance a program in a pane belongs to, by what Mimir put into
    /// the environment of the pane. A value that is no name is refused: it
    /// is never taken for production.
    pub fn of_pane(variable: impl Fn(&str) -> Option<String>) -> Result<Self, NotAName> {
        match variable(VARIABLE) {
            None => Ok(Self::PRODUCTION),
            Some(name) => Self::named(&name),
        }
    }

    /// Its name; `None` for production.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Whether this is the user's own Mimir.
    pub fn is_production(&self) -> bool {
        self.name.is_none()
    }

    /// `base`, with the name behind it.
    fn with_name(&self, base: &str) -> String {
        match &self.name {
            None => base.to_owned(),
            Some(name) => format!("{base}-{name}"),
        }
    }

    /// What its directory below each of the user's directories (data,
    /// configuration, state, cache, runtime) is called.
    pub fn directory(&self) -> String {
        self.with_name(DIRECTORY)
    }

    /// Its directory below the home on a host, with the sockets of hooks.
    pub fn host_directory(&self) -> String {
        format!(".{}", self.directory())
    }

    /// Its directory below the home on a host for what is uploaded to be
    /// pasted.
    pub fn host_upload_directory(&self) -> String {
        format!(".cache/{}/paste", self.with_name(SHORT))
    }

    /// Its tmux server, here and on hosts (`tmux -L`).
    pub fn tmux_server(&self) -> String {
        self.with_name(SHORT)
    }

    /// The attribute its secrets carry in the system's keyring.
    pub fn keyring_application(&self) -> String {
        self.with_name(SHORT)
    }

    /// The name one of Mimir's hooks has on a host or in a settings file:
    /// `word`, with the name of the instance behind it. By it an instance
    /// tells its own entries from those of another.
    pub fn hook_word(&self, word: &str) -> String {
        self.with_name(word)
    }

    /// The title of its window: another instance is marked wherever a
    /// window is named.
    pub fn window_title(&self) -> String {
        match &self.name {
            None => "Mimir".to_owned(),
            Some(name) => format!("[{name}] Mimir"),
        }
    }

    /// What the window system knows its windows by, and the name of the
    /// desktop entry of production.
    pub fn app_id(&self) -> String {
        match &self.name {
            None => APP_ID.to_owned(),
            Some(name) => format!("{APP_ID}.{name}"),
        }
    }

    /// Its directory with the entries. `variable` looks up an environment
    /// variable, here and below; `None` where the environment names no
    /// absolute place.
    pub fn data(&self, variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        Some(user_data(&variable)?.join(self.directory()))
    }

    /// Its vault: beside the entries, never inside them.
    pub fn vault(&self, variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        Some(user_data(&variable)?.join(format!("{}-vault", self.directory())))
    }

    /// Its record of what the agents did, beside the entries.
    pub fn record(&self, variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        Some(user_data(&variable)?.join(format!("{}-record", self.directory())))
    }

    /// Its directory of settings files.
    pub fn configuration(&self, variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        let base = below_home(&variable, "XDG_CONFIG_HOME", &[".config"])?;
        Some(base.join(self.directory()))
    }

    /// Its directory for the state of this device.
    pub fn state(&self, variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        let base = below_home(&variable, "XDG_STATE_HOME", &[".local", "state"])?;
        Some(base.join(self.directory()))
    }

    /// Where tmux puts the socket of its own server (`tmux -L`) for the
    /// user with this number: below `TMUX_TMPDIR` if that names an absolute
    /// path, else below `/tmp`. The one place that says it: the window
    /// lists it, and the uninstall looks there for a server that still runs.
    pub fn tmux_socket(&self, variable: impl Fn(&str) -> Option<String>, user: u32) -> PathBuf {
        absolute(&variable, "TMUX_TMPDIR")
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join(format!("tmux-{user}"))
            .join(self.tmux_server())
    }

    /// Its directory of sockets and of what goes with the login. There is
    /// no place that would do in its stead.
    pub fn runtime(&self, variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        Some(absolute(&variable, "XDG_RUNTIME_DIR")?.join(self.directory()))
    }
}

/// Every place where the socket of a server of this name (`tmux -L`) of this
/// user can lie: below `TMUX_TMPDIR`, whatever it says, and below `/tmp`,
/// which tmux takes where the variable is not set or names no directory. For
/// whoever has to know that there is none; [`Instance::tmux_socket`] names the
/// one to expect.
pub(crate) fn tmux_socket_places(
    tmux_tmpdir: Option<&OsStr>,
    user: u32,
    name: &str,
) -> Vec<PathBuf> {
    let below = |directory: &OsStr| {
        let sockets = PathBuf::from(directory).join(format!("tmux-{user}"));
        sockets.join(name)
    };
    let named = tmux_tmpdir.filter(|directory| !directory.is_empty());
    named
        .into_iter()
        .chain([OsStr::new("/tmp")])
        .map(below)
        .collect()
}

fn absolute(variable: impl Fn(&str) -> Option<String>, name: &str) -> Option<PathBuf> {
    variable(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn below_home(
    variable: impl Fn(&str) -> Option<String>,
    name: &str,
    otherwise: &[&str],
) -> Option<PathBuf> {
    absolute(&variable, name).or_else(|| {
        let home = absolute(&variable, "HOME")?;
        Some(otherwise.iter().fold(home, |path, part| path.join(part)))
    })
}

fn user_data(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    below_home(variable, "XDG_DATA_HOME", &[".local", "share"])
}

#[cfg(test)]
#[path = "instance_socket_tests.rs"]
mod socket_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use mimir_judge::names::{is_a_directory, is_a_host_directory, is_a_record};

    fn environment(name: &str) -> Option<String> {
        match name {
            "HOME" => Some("/home/u".to_owned()),
            "XDG_RUNTIME_DIR" => Some("/run/user/1000".to_owned()),
            _ => None,
        }
    }

    #[test]
    fn a_name_is_short_plain_and_forms_no_path_and_no_other_directory() {
        for name in ["dev", "a", "test-2", "abcdefghijklmnop"] {
            assert_eq!(Instance::named(name).unwrap().name(), Some(name));
        }
        for name in [
            "",
            "-dev",
            "dev-",
            "a--b",
            "Dev",
            "1dev",
            "..",
            ".",
            "a/b",
            "a.b",
            "a b",
            "a_b",
            "dé",
            "a\0",
            "a\n",
            "abcdefghijklmnopq",
            "record",
            "vault",
            "install",
            "x-record",
            "vault-x",
            "a-install-b",
            "$HOME",
            "~",
        ] {
            assert_eq!(Instance::named(name), Err(NotAName), "{name:?}");
        }
    }

    #[test]
    fn production_keeps_the_paths_it_always_had() {
        let mimir = Instance::PRODUCTION;
        let is = |path: Option<PathBuf>, expected: &str| assert_eq!(path, Some(expected.into()));
        is(mimir.data(environment), "/home/u/.local/share/mimir-rs");
        is(
            mimir.vault(environment),
            "/home/u/.local/share/mimir-rs-vault",
        );
        is(
            mimir.record(environment),
            "/home/u/.local/share/mimir-rs-record",
        );
        is(mimir.configuration(environment), "/home/u/.config/mimir-rs");
        is(mimir.state(environment), "/home/u/.local/state/mimir-rs");
        is(mimir.runtime(environment), "/run/user/1000/mimir-rs");
        assert_eq!(mimir.host_directory(), ".mimir-rs");
        assert_eq!(mimir.host_upload_directory(), ".cache/mimir/paste");
        assert_eq!(mimir.tmux_server(), "mimir");
        assert_eq!(mimir.keyring_application(), "mimir");
        assert_eq!(mimir.hook_word("mimir-check"), "mimir-check");
        assert_eq!(mimir.window_title(), "Mimir");
    }

    #[test]
    fn no_directory_of_one_instance_is_one_of_another_or_inside_it() {
        let instances = [
            Instance::PRODUCTION,
            Instance::named("dev").unwrap(),
            Instance::named("dev-2").unwrap(),
        ];
        let places = |of: &Instance| {
            [
                of.data(environment),
                of.vault(environment),
                of.record(environment),
                of.configuration(environment),
                of.state(environment),
                of.runtime(environment),
                Some(of.host_directory().into()),
                Some(of.host_upload_directory().into()),
                Some(of.tmux_server().into()),
            ]
            .map(Option::unwrap)
        };
        let all: Vec<PathBuf> = instances.iter().flat_map(places).collect();
        for (index, one) in all.iter().enumerate() {
            for (other_index, other) in all.iter().enumerate() {
                assert!(
                    index == other_index || !other.starts_with(one),
                    "{other:?} is in {one:?}"
                );
            }
        }
    }

    #[test]
    fn a_pane_says_its_instance_and_nonsense_is_never_production() {
        let says = |value: &'static str| {
            Instance::of_pane(move |name| (name == VARIABLE).then(|| value.to_owned()))
        };
        assert_eq!(Instance::of_pane(|_| None), Ok(Instance::PRODUCTION));
        assert_eq!(says("dev"), Instance::named("dev"));
        assert_eq!(says(""), Err(NotAName));
        assert_eq!(says("../x"), Err(NotAName));
    }

    #[test]
    fn the_directories_of_every_instance_are_known_as_such() {
        for name in [
            "mimir-rs",
            "mimir-rs-dev",
            "mimir-rs-vault",
            "mimir-rs-dev-record",
        ] {
            assert!(is_a_directory(name), "{name}");
        }
        for name in ["mimir", "mimir-rsx", "xmimir-rs", ".mimir-rs"] {
            assert!(!is_a_directory(name), "{name}");
        }
        assert!(is_a_host_directory(".mimir-rs") && is_a_host_directory(".mimir-rs-dev"));
        assert!(is_a_record("mimir-rs-record") && is_a_record("mimir-rs-dev-record"));
        assert!(!is_a_record("mimir-rs-dev"));
    }
}
