//! What a program in a box finds of what is outside (`docs/SPEC.md`, "Wie die
//! Box gebaut ist"). Worked out from directories, the environment and what
//! lies in a few directories; nothing is changed here, so it can be tested as
//! it is.
//!
//! The shared places (`/tmp`, `/dev/shm`, the directory of the login) are
//! given by a list of what is **let in**: a list of what is hidden there
//! always forgets a socket (findings A6, A7 and A10 of the review of 30
//! December 2026). The home of the user is shared, and there the directories
//! of Mimir are hidden one by one.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use mimir_box::{Hide, LetIn, Own, Plan};

use crate::instance::{self, Instance};

/// The variables that lead to what is not there: with them a program would
/// try a door that is gone.
pub(super) const FORGET: [&str; 15] = [
    "TMUX",
    "TMUX_PANE",
    "STY",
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

/// The directories every program of the machine shares, of which each box has
/// its own.
pub(super) const SHARED: [&str; 2] = ["/tmp", "/dev/shm"];
/// Ways of the whole machine to have a program started outside or to reach
/// another terminal, and where it hands out keys as they are pressed and
/// takes made-up ones, for whoever is in the group for it.
const OF_THE_MACHINE: [&str; 7] = [
    "/run/docker.sock",
    "/var/run/docker.sock",
    "/run/podman",
    "/run/containerd",
    "/run/screen",
    "/dev/input",
    "/dev/uinput",
];
/// What of the directory of the login is let in beside Mimir's sockets and
/// the agent of `ssh`: the agent of GnuPG, for signed commits.
const OF_THE_LOGIN: &str = "gnupg";

/// The directories in which every Mimir of the user keeps its own, the
/// sockets of its tmux server and its programs.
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
    /// Programs that are started outside every box and that the user could
    /// replace: `mimir` and `mimir-hook` of this run and of the installation,
    /// and helpers (findings A1, N2 and N3).
    pub(super) programs: Vec<PathBuf>,
    /// The links that lead to all of these. What lies above one is held; the
    /// link itself cannot be.
    pub(super) links: Vec<PathBuf>,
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
            programs: Vec::new(),
            links: Vec::new(),
        }
    }

    /// Each list, for whoever does the same with all of them.
    pub(super) fn lists(&mut self) -> [&mut Vec<PathBuf>; 7] {
        [
            &mut self.entries,
            &mut self.settings,
            &mut self.state,
            &mut self.sockets,
            &mut self.tmux,
            &mut self.programs,
            &mut self.links,
        ]
    }

    /// The same places without a link in their paths, and the links that led
    /// to them. One that is not there stays as it is named.
    pub(super) fn resolved(mut self) -> Self {
        let mut links = Vec::new();
        for path in self.lists().into_iter().flatten() {
            for link in crate::who_writes::links_to(path) {
                if !links.contains(&link) {
                    links.push(link);
                }
            }
            if let Ok(whole) = std::fs::canonicalize(&*path) {
                *path = whole;
            }
        }
        self.links = links;
        self
    }

    /// These and others: whoever started the box may have another
    /// environment than the box itself.
    pub(super) fn and(mut self, mut others: Self) -> Self {
        for (mine, more) in self.lists().into_iter().zip(others.lists()) {
            for path in std::mem::take(more) {
                if !mine.contains(&path) {
                    mine.push(path);
                }
            }
        }
        self
    }
}

/// What an entry of a directory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum What {
    Directory,
    Link,
    Other,
}

/// What lies in a directory, by name; an error where nobody can say.
pub(super) type Found = io::Result<Vec<(OsString, What)>>;

/// What the plan asks of the machine.
pub(super) struct Machine<'a> {
    pub(super) user: u32,
    pub(super) variable: &'a dyn Fn(&str) -> Option<OsString>,
    /// What lies in a directory. Nothing where there is none.
    pub(super) list: &'a dyn Fn(&Path) -> Found,
    /// Whether the user can make, rename and remove entries of a directory,
    /// now or after a `chmod` of their own (`crate::who_writes`).
    pub(super) can_change: &'a dyn Fn(&Path) -> bool,
}

/// What the box is built of. A place that is not there may be among it. An
/// error where a directory with Mimir's own is there and cannot be read: what
/// lies in it would then be hidden from nobody.
pub(super) fn plan(bases: &Bases, machine: &Machine<'_>) -> io::Result<Plan> {
    let path_in = |name: &str| {
        (machine.variable)(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let mut let_in = Vec::new();
    let mut hide = Vec::new();
    let mut read_only = bases.programs.clone();
    // Whose way must not be moved: these and everything above them.
    let mut held: Vec<PathBuf> = bases.programs.clone();
    held.extend(bases.links.iter().cloned());

    // The directories of the login. Mimir's sockets are let in as a
    // directory: a Mimir that is started anew makes new ones there. To be
    // read only: whoever could replace `control.sock` would hear every client
    // and every hook of every pane (finding A3).
    for base in &bases.sockets {
        let mut inside = Vec::new();
        for name in of_mimir((machine.list)(base)?, None) {
            let sockets = base.join(&name);
            // One that cannot be read is not let in: nobody could say which
            // directories lie beside the sockets.
            let Ok(beside) = (machine.list)(&sockets) else {
                continue;
            };
            inside.push(PathBuf::from(name));
            // Shared SSH connections, the hooks of hosts, files of a login.
            // Not what a link leads to: Mimir makes none there.
            for (name, what) in beside {
                if what == What::Directory {
                    hide.push(Hide::whole(sockets.join(name)));
                }
            }
        }
        inside.push(PathBuf::from(OF_THE_LOGIN));
        let_in.extend(inside.iter().map(|name| (base.join(name), true)));
        held.push(base.clone());
    }
    let_in.extend(path_in("SSH_AUTH_SOCK").map(|path| (path, true)));
    // A home below `/tmp` is the home all the same, and so are programs there.
    let_in.extend(path_in("HOME").map(|path| (path, false)));
    let_in.extend(bases.programs.iter().map(|path| (path.clone(), true)));

    let own = SHARED
        .map(|path| Own {
            path: PathBuf::from(path),
            let_in: below(&let_in, Path::new(path)),
        })
        .to_vec();
    // Before what is hidden in what they let in.
    let logins = bases
        .sockets
        .iter()
        .filter(|base| !is_shared(base))
        .map(|base| Hide {
            path: base.clone(),
            let_in: below(&let_in, base),
            writable: true,
        });
    let mut hidden: Vec<Hide> = logins.collect();
    hidden.append(&mut hide);

    // Every Mimir of this user: no pane of one reaches the files of another.
    let current = Instance::of_pane(|name| (machine.variable)(name)?.into_string().ok())
        .unwrap_or_default();
    for (directories, stays) in [
        (&bases.entries, kept_of_the_entries()),
        (
            &bases.settings,
            Some(OsString::from(crate::client_keys::KEY_DIRECTORY)),
        ),
        (&bases.state, None),
    ] {
        for base in directories {
            let found = (machine.list)(base)?;
            if found.iter().any(is_installation) {
                read_only.push(base.join(instance::INSTALLATION));
            }
            for name in of_mimir(found, Some(&current)) {
                // Of the vault and the record nothing stays, whatever it is
                // called.
                let stays = stays.clone().filter(|_| !is_vault_or_record(&name));
                hidden.push(Hide {
                    path: base.join(&name),
                    let_in: stays
                        .map(|name| LetIn {
                            name: PathBuf::from(name),
                            read_only: true,
                        })
                        .into_iter()
                        .collect(),
                    writable: false,
                });
            }
            held.push(base.join(instance::INSTALLATION));
        }
    }
    // The directory of all servers of the user, whatever they are called. A
    // server Mimir was told to use elsewhere has its socket hidden alone.
    let of_the_user = format!("tmux-{}", machine.user);
    for socket in &bases.tmux {
        let directory = socket
            .parent()
            .filter(|parent| parent.file_name() == Some(OsStr::new(&of_the_user)));
        let place = directory.unwrap_or(socket);
        hidden.push(Hide::whole(place));
        held.push(place.to_owned());
    }
    hidden.extend(OF_THE_MACHINE.map(Hide::whole));
    hidden.extend(path_in("XAUTHORITY").map(Hide::whole));
    hidden.extend(path_in("HOME").map(|home| Hide::whole(home.join(".Xauthority"))));
    for (name, start) in [
        ("DOCKER_HOST", "unix://"),
        ("CONTAINER_HOST", "unix://"),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path="),
    ] {
        hidden.extend(socket_in((machine.variable)(name), start).map(Hide::whole));
    }
    let mut seen = Vec::new();
    hidden.retain(|one| {
        let new = !seen.contains(&one.path);
        if new {
            seen.push(one.path.clone());
        }
        new
    });
    Ok(Plan {
        own,
        hold: ways_to(&held, machine.can_change),
        read_only,
        hide: hidden,
    })
}

/// Whether a path lies in one of the directories a box has for itself.
fn is_shared(path: &Path) -> bool {
    SHARED.iter().any(|shared| path.starts_with(shared))
}

/// What of these paths is let in below a directory. One that lies in another
/// and is let in the same way is there with it (`gnupg` and the socket of its
/// agent for `ssh`; finding N1); one to be only read in a place that can be
/// written stays, or it could be replaced.
fn below(let_in: &[(PathBuf, bool)], directory: &Path) -> Vec<LetIn> {
    let mut found: Vec<LetIn> = Vec::new();
    for (path, read_only) in let_in {
        let Ok(name) = path.strip_prefix(directory) else {
            continue;
        };
        if name.as_os_str().is_empty() || found.iter().any(|one| one.name == name) {
            continue;
        }
        found.push(LetIn {
            name: name.to_owned(),
            read_only: *read_only,
        });
    }
    // One below another comes after it: it is bound into what is there.
    found.sort_by_key(|one| one.name.components().count());
    let mut kept: Vec<LetIn> = Vec::new();
    for one in found {
        // The innermost of those around it decides what it would be there.
        let around = kept
            .iter()
            .rev()
            .find(|other| one.name.starts_with(&other.name));
        if around.is_none_or(|other| other.read_only != one.read_only) {
            kept.push(one);
        }
    }
    kept
}

/// Every directory above these places that the user could move away, the
/// outer ones first: one whose own directory they can change (findings A4 and
/// N5; `mimir_box::Plan::hold`).
fn ways_to(places: &[PathBuf], can_change: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut ways: Vec<PathBuf> = Vec::new();
    for place in places {
        for way in place.ancestors().skip(1) {
            let movable = way.parent().is_some_and(can_change);
            if movable && !ways.iter().any(|known| known == way) {
                ways.push(way.to_owned());
            }
        }
    }
    ways.sort_by_key(|way| way.components().count());
    ways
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

/// The installation: no secret, and the programs of a pane are a part of it.
fn is_installation((name, what): &(OsString, What)) -> bool {
    *what == What::Directory && name == instance::INSTALLATION
}

/// Those of these entries that are directories of a Mimir. A link of such a
/// name is followed only where it is one of `current`: anybody of the user's
/// can lay a link `mimir-rs-x` to the home, and every box would hide the home
/// (finding A5).
fn of_mimir(
    found: Vec<(OsString, What)>,
    current: Option<&Instance>,
) -> impl Iterator<Item = OsString> {
    // Its directories by their names, whatever they are below.
    let root = |name: &str| (name == "HOME").then(|| "/".to_owned());
    let own: Vec<OsString> = current
        .into_iter()
        .flat_map(|mimir| [mimir.data(root), mimir.vault(root), mimir.record(root)])
        .flatten()
        .filter_map(|path| Some(path.file_name()?.to_owned()))
        .collect();
    found.into_iter().filter_map(move |(name, what)| {
        let of_mimir = name.to_str().is_some_and(|name| {
            mimir_judge::names::is_a_directory(name) && name != instance::INSTALLATION
        });
        let counts = match what {
            What::Directory => true,
            What::Link => own.contains(&name),
            What::Other => false,
        };
        (of_mimir && counts).then_some(name)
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
