//! Which places a program in a box does not see (`docs/SPEC.md`, "Wie die
//! Box gebaut ist"). Worked out from directories, the environment and what
//! lies in a few directories; nothing is changed here, so it can be tested
//! as it is.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use mimir_box::Hide;

use crate::instance::{self, Instance};

/// The variables that lead to what is hidden: with them a program would try
/// a door that is not there.
pub(super) const FORGET: [&str; 14] = [
    "TMUX",
    "TMUX_PANE",
    "DBUS_SESSION_BUS_ADDRESS",
    "DBUS_STARTER_ADDRESS",
    "DBUS_STARTER_BUS_TYPE",
    "AT_SPI_BUS_ADDRESS",
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "DISPLAY",
    "XAUTHORITY",
    "SWAYSOCK",
    "I3SOCK",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "NIRI_SOCKET",
];

/// In the directory of the login: a way to have a program started outside.
const STARTS_OUTSIDE: [&str; 5] = ["bus", "systemd", "at-spi", "docker.sock", "podman"];
/// The same for the whole machine.
const STARTS_OUTSIDE_HERE: [&str; 4] = [
    "/run/docker.sock",
    "/var/run/docker.sock",
    "/run/podman",
    "/run/containerd",
];
/// How the sockets of the display and of what manages its windows begin.
const OF_THE_DISPLAY: [&str; 7] = [
    "wayland-",
    "sway-ipc.",
    "i3",
    "hypr",
    "niri.",
    "wayfire",
    ".mutter-Xwaylandauth",
];
/// Where X11 has its sockets, and where the system hands out keys as they
/// are pressed and takes made-up ones, for whoever is in the group for it.
const SCREEN_AND_KEYS: [&str; 3] = ["/tmp/.X11-unix", "/dev/input", "/dev/uinput"];

/// The directories in which every Mimir of the user keeps its own, and the
/// sockets of its tmux server.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Bases {
    /// Beside each other: the entries, the vault, the record.
    pub(super) entries: Vec<PathBuf>,
    pub(super) settings: Vec<PathBuf>,
    /// The state of this device, with the logs.
    pub(super) state: Vec<PathBuf>,
    /// The directories of the login, with the sockets.
    pub(super) sockets: Vec<PathBuf>,
    /// Sockets of tmux servers.
    pub(super) tmux: Vec<PathBuf>,
}

impl Bases {
    /// As this environment says, in the words the program itself uses.
    pub(super) fn of(variable: impl Fn(&str) -> Option<String>, user: u32) -> Self {
        let mimir = Instance::PRODUCTION;
        let above = |path: Option<PathBuf>| {
            let above = path.as_deref().and_then(Path::parent).map(Path::to_owned);
            above.into_iter().collect::<Vec<_>>()
        };
        let mut sockets = above(mimir.runtime(&variable));
        // Where the system puts it, whatever the variable says, and where
        // Mimir makes one in a login without.
        sockets.push(PathBuf::from("/run/user").join(user.to_string()));
        sockets.push(Path::new(crate::FALLBACK_BASE).join(instance::runtime_fallback(user)));
        Self {
            entries: above(mimir.data(&variable)),
            settings: above(mimir.configuration(&variable)),
            state: above(mimir.state(&variable)),
            sockets,
            tmux: instance::tmux_socket_places(
                variable("TMUX_TMPDIR").as_deref().map(OsStr::new),
                user,
                &mimir.tmux_server(),
            ),
        }
    }

    /// These and others: whoever started the box may have another
    /// environment than the box itself.
    pub(super) fn and(mut self, others: Self) -> Self {
        for (mine, more) in [
            (&mut self.entries, others.entries),
            (&mut self.settings, others.settings),
            (&mut self.state, others.state),
            (&mut self.sockets, others.sockets),
            (&mut self.tmux, others.tmux),
        ] {
            for path in more {
                if !mine.contains(&path) {
                    mine.push(path);
                }
            }
        }
        self
    }
}

/// What lies in a directory, by name, and whether each is a directory. None
/// where the directory is not there.
pub(super) type List<'a> = &'a dyn Fn(&Path) -> io::Result<Vec<(OsString, bool)>>;

/// Everything a program in the box does not see. A place that is not there
/// may be among it. An error where a directory is there and cannot be read:
/// what lies in it would then be hidden from nobody.
pub(super) fn plan(
    bases: &Bases,
    variable: impl Fn(&str) -> Option<OsString>,
    user: u32,
    list: List<'_>,
) -> io::Result<Vec<Hide>> {
    let mut hide: Vec<Hide> = Vec::new();
    // All of them, of every Mimir of this user: no pane of one reaches the
    // files of another.
    for (directories, stays) in [
        (&bases.entries, kept_of_the_entries()),
        (
            &bases.settings,
            Some(OsString::from(crate::client_keys::KEY_DIRECTORY)),
        ),
        (&bases.state, None),
    ] {
        for base in directories {
            for name in of_mimir(list(base)?) {
                // Of the vault and the record nothing stays, whatever it is
                // called.
                let stays = stays.clone().filter(|_| !is_vault_or_record(&name));
                hide.push(Hide {
                    path: base.join(name),
                    keep: stays.into_iter().collect(),
                });
            }
        }
    }
    for base in &bases.sockets {
        let found = list(base)?;
        let begins = |name: &OsStr, with: &[&str]| {
            name.to_str()
                .is_some_and(|name| with.iter().any(|start| name.starts_with(start)))
        };
        for (name, _) in &found {
            if begins(name, &OF_THE_DISPLAY) {
                hide.push(Hide::whole(base.join(name)));
            }
        }
        hide.extend(STARTS_OUTSIDE.map(|name| Hide::whole(base.join(name))));
        // The sockets of Mimir stay, in their directory: a Mimir that is
        // started anew makes new ones there. The directories beside them
        // (shared SSH connections, files of a login) do not.
        for name in of_mimir(found) {
            let sockets = base.join(name);
            for (inside, is_directory) in list(&sockets)? {
                if is_directory {
                    hide.push(Hide::whole(sockets.join(inside)));
                }
            }
        }
    }
    // The directory of all servers of the user, whatever they are called. A
    // server Mimir was told to use elsewhere has its socket hidden alone.
    let of_the_user = format!("tmux-{user}");
    for socket in &bases.tmux {
        let directory = socket
            .parent()
            .filter(|parent| parent.file_name() == Some(OsStr::new(&of_the_user)));
        hide.push(Hide::whole(directory.unwrap_or(socket)));
    }
    hide.extend(SCREEN_AND_KEYS.map(Hide::whole));
    hide.extend(STARTS_OUTSIDE_HERE.map(Hide::whole));
    let path_in = |name: &str| {
        variable(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    hide.extend(path_in("XAUTHORITY").map(Hide::whole));
    hide.extend(path_in("HOME").map(|home| Hide::whole(home.join(".Xauthority"))));
    for (name, start) in [
        ("DOCKER_HOST", "unix://"),
        ("CONTAINER_HOST", "unix://"),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path="),
    ] {
        hide.extend(socket_in(variable(name), start).map(Hide::whole));
    }
    let mut seen = Vec::new();
    hide.retain(|one| {
        let new = !seen.contains(&one.path);
        if new {
            seen.push(one.path.clone());
        }
        new
    });
    Ok(hide)
}

/// The directory of the settings Mimir writes for Claude Code, by its name
/// among the entries: Claude Code is started with that file in a pane.
fn kept_of_the_entries() -> Option<OsString> {
    let file = crate::claude_hooks::mimir_settings_path(Path::new(""));
    Some(file.parent()?.as_os_str().to_owned())
}

/// Whether a directory beside the entries is a vault or a record: no
/// instance has a name that ends so (`crate::instance`).
fn is_vault_or_record(name: &OsStr) -> bool {
    name.to_str()
        .is_none_or(|name| name.ends_with("-vault") || mimir_judge::names::is_a_record(name))
}

/// Those of these names that are directories of a Mimir, but for the
/// installation, which is no secret and of which the programs of a pane are
/// a part.
fn of_mimir(found: Vec<(OsString, bool)>) -> impl Iterator<Item = OsString> {
    found.into_iter().map(|(name, _)| name).filter(|name| {
        name.to_str().is_some_and(|name| {
            mimir_judge::names::is_a_directory(name) && name != instance::INSTALLATION
        })
    })
}

/// The path of a socket in the address of a variable.
fn socket_in(value: Option<OsString>, start: &str) -> Option<PathBuf> {
    let value = value?.into_string().ok()?;
    let path = value.strip_prefix(start)?;
    // An address of the bus may go on behind the path.
    let path = PathBuf::from(path.split([',', ';']).next()?);
    path.is_absolute().then_some(path)
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
