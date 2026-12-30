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
//!
//! The same holds for the two directories of the whole machine in which its
//! services and its devices show themselves (`/run` and `/dev`, since the
//! round of 30 December 2026 on "Warum die Box ab Werk noch aus ist"): a list
//! of what is let in, and everything else is not there. And for every name at
//! which a program listens right now, wherever it lies: what is not let in is
//! covered ([`Machine::sockets`], and [`super::listeners`] for sockets that
//! are called otherwise by now). A list of the services somebody knew
//! (`docker.sock`) had forgotten the bus of the system, LXD, Incus, libvirt,
//! the reader of smart cards and the devices of hardware keys.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use mimir_box::{Hide, LetIn, Named, Own, Plan, Refused, Step};

use super::listeners::Question;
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
/// Where the services of the machine show themselves, and where the logins
/// have their directories.
const RUN: &str = "/run";
/// The same directory under its older name, where that is no link to it.
const OLD_RUN: &str = "/var/run";
/// What of it is let in beside the directories of the login, and whether it
/// is only to be read: how names of machines and users are looked up (with
/// what they are asked through: nothing there starts anything), who is
/// logged in, what is known of devices, and the disks the user plugged in.
/// Where the programs of a system lie there (NixOS, Guix) they are let in to
/// be run.
const OF_RUN: [(&str, bool); 13] = [
    ("systemd/resolve", true),
    ("systemd/userdb", true),
    ("NetworkManager/resolv.conf", true),
    ("NetworkManager/no-stub-resolv.conf", true),
    ("resolvconf", true),
    ("avahi-daemon/socket", true),
    ("nscd/socket", true),
    ("utmp", true),
    ("udev/data", true),
    ("media", false),
    ("wrappers", false),
    ("setuid-programs", false),
    ("privileged", false),
];
/// The sockets the C library asks when it looks up the name of a machine or
/// of a user, each by its whole name: `nss-resolve`, `nss-mdns`, `nscd`,
/// `nss-systemd` and `sssd`. Nothing else in their directories is let in, for
/// sockets lie beside them that start something or check a password.
const LOOK_UP_NAMES: [&str; 7] = [
    "/run/systemd/resolve/io.systemd.Resolve",
    "/run/avahi-daemon/socket",
    "/run/nscd/socket",
    "/run/systemd/userdb/io.systemd.Multiplexer",
    "/run/systemd/userdb/io.systemd.DynamicUser",
    "/run/systemd/userdb/io.systemd.Home",
    "/var/lib/sss/pipes/nss",
];
/// Links there that lead to the programs of such a system: made anew with
/// what they name.
const LINKS_OF_RUN: [&str; 4] = [
    "current-system",
    "booted-system",
    "opengl-driver",
    "opengl-driver-32",
];
/// How the sockets of GnuPG begin in its own directory.
const SOCKETS_OF_GNUPG: &str = "S.";
/// The file programs read to find the servers for names. Where it is a link
/// into [`RUN`], what it names is let in.
const NAME_SERVERS: &str = "/etc/resolv.conf";
/// Where the devices of the machine are.
const DEVICES: &str = "/dev";
/// The devices every program needs, and the two directories a box has its
/// own of. Everything else is not there: keyboards, hardware keys and smart
/// cards (`hidraw`, `bus/usb`), serial lines, disks, cameras, sound, and what
/// is plugged in later.
const OF_DEVICES: [&str; 9] = [
    "null", "zero", "full", "random", "urandom", "tty", "ptmx", "pts", "shm",
];
/// The names there that are links on every machine, and what they name.
const LINKS_OF_DEVICES: [(&str, &str); 4] = [
    ("fd", "/proc/self/fd"),
    ("stdin", "/proc/self/fd/0"),
    ("stdout", "/proc/self/fd/1"),
    ("stderr", "/proc/self/fd/2"),
];
/// The device for new terminals, and what it names where it is a link.
const NEW_TERMINAL: (&str, &str) = ("ptmx", "pts/ptmx");
/// Services of the whole machine that listen outside [`RUN`] and may begin to
/// listen after a box was made: the directories they do it in, not the
/// sockets, which a service makes anew when it starts (finding M5). What
/// listens when the box is made is found by [`Machine::sockets`], whatever it
/// is called.
const LISTEN_ELSEWHERE: [&str; 4] = [
    "/var/lib/lxd",
    "/var/lib/incus",
    "/var/snap/lxd/common/lxd",
    "/var/lib/libvirt",
];
/// Where `ssh` puts the sockets of shared connections in the home, as most
/// users name it. Looked through for sockets whatever is listed.
const OF_SSH: &str = ".ssh";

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
    /// Every name at which a program of the machine may be listening right now
    /// (`super::listeners`). An error where the system does not say it: then
    /// no box is made.
    pub(super) sockets: &'a dyn Fn(&Question<'_>) -> Result<Vec<PathBuf>, Refused>,
    /// What a link names, as it is written. `None` for what is no link.
    pub(super) names: &'a dyn Fn(&Path) -> Option<PathBuf>,
    /// The whole path of what a name leads to, without a link in it. `None`
    /// where it leads to nothing.
    pub(super) whole: &'a dyn Fn(&Path) -> Option<PathBuf>,
}

impl Machine<'_> {
    /// What lies in a directory; the refusal names the one that does not say.
    fn listed(&self, directory: &Path) -> Result<Vec<(OsString, What)>, Refused> {
        (self.list)(directory).map_err(|error| Refused {
            step: Step::Hide,
            error,
            path: Some(directory.to_owned()),
        })
    }

    /// A name as it is given, and with the links in its directories resolved:
    /// what listens is found under the second (`super::listeners`). The last
    /// part is never followed, for a link there could name anything.
    fn both_names(&self, name: PathBuf) -> impl Iterator<Item = PathBuf> {
        let directory = name.parent().and_then(|directory| (self.whole)(directory));
        let real = directory
            .zip(name.file_name())
            .map(|(directory, file)| directory.join(file));
        std::iter::once(name).chain(real)
    }
}

/// What the box is built of. A place that is not there may be among it. An
/// error where a directory with Mimir's own is there and cannot be read: what
/// lies in it would then be hidden from nobody.
pub(super) fn plan(bases: &Bases, machine: &Machine<'_>) -> Result<Plan, Refused> {
    let path_in = |name: &str| {
        (machine.variable)(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let mut let_in = Vec::new();
    let mut hide = Vec::new();
    // Directories in which a program may listen and be reached from a box.
    let mut listens: Vec<PathBuf> = Vec::new();
    // What of `RUN` is let in: its name, and whether only to be read.
    let mut of_run: Vec<(PathBuf, bool)> = Vec::new();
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
        for name in of_mimir(machine.listed(base)?, None) {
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
        listens.extend(inside.iter().map(|name| base.join(name)));
        held.push(base.clone());
        // The directory itself stays where it is; what of it is let in is
        // said by the cover on it, below.
        of_run.push((base.clone(), false));
    }
    let_in.extend(path_in("SSH_AUTH_SOCK").map(|path| (path, true)));
    // Where it lies in no directory of a login, which is let in with it.
    let outside_a_login = |path: &PathBuf| !bases.sockets.iter().any(|base| path.starts_with(base));
    let agent = path_in("SSH_AUTH_SOCK").filter(outside_a_login);
    of_run.extend(agent.map(|path| (path, true)));
    // Each by its one name: the agent of `ssh`, and what looks up names. And
    // the agents of GnuPG where they have no directory of a login, by theirs.
    // Not what lies below: a variable that names `/` would let every socket of
    // the machine in.
    let looks_up = LOOK_UP_NAMES.iter().map(PathBuf::from);
    let under_the_older_name = LOOK_UP_NAMES.iter().filter_map(|name| {
        let below = Path::new(name).strip_prefix(RUN).ok()?;
        Some(Path::new(OLD_RUN).join(below))
    });
    let by_name: Vec<PathBuf> = path_in("SSH_AUTH_SOCK")
        .into_iter()
        .chain(looks_up)
        .chain(under_the_older_name)
        .flat_map(|name| machine.both_names(name))
        .collect();
    let whole = |directory: PathBuf| {
        let real = (machine.whole)(&directory);
        std::iter::once(directory).chain(real)
    };
    let of_gnupg: Vec<PathBuf> = path_in("GNUPGHOME")
        .into_iter()
        .chain(path_in("HOME").map(|home| home.join(".gnupg")))
        .flat_map(whole)
        .collect();
    let listens: Vec<PathBuf> = listens.into_iter().flat_map(whole).collect();
    let is_let_in = |name: &Path| {
        let is_gnupgs = name
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|file| file.starts_with(SOCKETS_OF_GNUPG))
            && name
                .parent()
                .is_some_and(|above| of_gnupg.iter().any(|home| home == above));
        by_name.iter().any(|allowed| allowed == name)
            || is_gnupgs
            || listens.iter().any(|allowed| name.starts_with(allowed))
    };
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
            links: Vec::new(),
        });
    // Before the directories of the login, which lie in it.
    let mut hidden = of_the_machine(machine, &of_run)?;
    hidden.extend(logins);
    hidden.append(&mut hide);

    // Every Mimir of this user: no pane of one reaches the files of another.
    let current =
        Instance::of_pane(|name| (machine.variable)(name)?.into_string().ok()).unwrap_or_default();
    for (directories, stays) in [
        (&bases.entries, kept_of_the_entries()),
        (
            &bases.settings,
            Some(OsString::from(crate::client_keys::KEY_DIRECTORY)),
        ),
        (&bases.state, None),
    ] {
        for base in directories {
            let found = machine.listed(base)?;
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
                    links: Vec::new(),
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
    hidden.extend(LISTEN_ELSEWHERE.map(Hide::whole));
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
    // Whatever listens right now and is not let in, wherever it lies. What
    // is in a directory that is covered is gone with it, and `mimir_box`
    // passes it over.
    let always: Vec<PathBuf> = path_in("HOME")
        .map(|home| home.join(OF_SSH))
        .into_iter()
        .collect();
    let shows = |path: &Path| is_shown(&own, &hidden, path);
    let sockets = (machine.sockets)(&Question {
        always: &always,
        is_shown: &shows,
    })?
    .into_iter()
    .filter(|name| !is_let_in(name))
    .collect();
    // The same names for the guard, which holds them against the name a
    // socket was bound to: an agent in the home lies under no cover, and
    // whatever a program lays at its name is not the agent (findings H2 and
    // M5 of the review of 30 December 2026).
    let exactly = by_name.iter().map(|name| Named {
        name: name.clone(),
        begins: false,
    });
    let of_gnupg = of_gnupg.iter().map(|home| Named {
        name: home.join(SOCKETS_OF_GNUPG),
        begins: true,
    });
    let by_name = exactly.chain(of_gnupg).collect();
    Ok(Plan {
        own,
        hold: ways_to(&held, machine.can_change),
        read_only,
        hide: hidden,
        sockets,
        by_name,
        // Not what is only read there (`systemd/userdb`): what a service puts
        // beside the sockets somebody looked at counts by its name or not at
        // all (finding L4).
        answers: listens,
    })
}

/// The covers on the two directories of the whole machine, with what is let
/// in of each. `of_run` is what this user needs of [`RUN`] beside what every
/// user does.
fn of_the_machine(machine: &Machine<'_>, of_run: &[(PathBuf, bool)]) -> Result<Vec<Hide>, Refused> {
    let run = Path::new(RUN);
    let mut let_in: Vec<(PathBuf, bool)> = OF_RUN
        .iter()
        .map(|&(name, read_only)| (run.join(name), read_only))
        .collect();
    let_in.extend(of_run.iter().cloned());
    // The file with the servers for names, where it lies there.
    let servers = (machine.whole)(Path::new(NAME_SERVERS));
    let_in.extend(
        servers
            .filter(|file| file.starts_with(run))
            .map(|file| (file, true)),
    );
    let links_in =
        |directory: &Path, wanted: &[&str]| -> Result<Vec<(PathBuf, PathBuf)>, Refused> {
            let mut links = Vec::new();
            for (name, what) in machine.listed(directory)? {
                let is_wanted = name.to_str().is_some_and(|name| wanted.contains(&name));
                if what != What::Link || !is_wanted {
                    continue;
                }
                if let Some(named) = (machine.names)(&directory.join(&name)) {
                    links.push((PathBuf::from(name), named));
                }
            }
            Ok(links)
        };
    let mut covers = vec![Hide {
        path: run.to_owned(),
        let_in: below(&let_in, run),
        writable: false,
        links: links_in(run, &LINKS_OF_RUN)?,
    }];
    // The older name, where it is a directory of its own: the same services
    // may show themselves there. As a link it leads to the cover above.
    let old = Path::new(OLD_RUN);
    let beside = match old.parent() {
        Some(above) => machine.listed(above)?,
        None => Vec::new(),
    };
    let is_its_own = beside.iter().any(|(known, what)| {
        Some(known.as_os_str()) == old.file_name() && *what == What::Directory
    });
    if is_its_own {
        let names = OF_RUN.iter().map(|&(name, read_only)| LetIn {
            name: PathBuf::from(name),
            read_only,
        });
        covers.push(Hide {
            path: old.to_owned(),
            let_in: names.collect(),
            writable: false,
            links: Vec::new(),
        });
    }
    // The devices. Not to be only read: a mount that is closed so lets no
    // device be opened, and none of these is the user's to change.
    let devices = Path::new(DEVICES);
    let found = machine.listed(devices)?;
    let is_link = |name: &str| {
        found
            .iter()
            .any(|(known, what)| known.as_os_str() == OsStr::new(name) && *what == What::Link)
    };
    let mut links: Vec<(PathBuf, PathBuf)> = LINKS_OF_DEVICES
        .iter()
        .map(|&(name, named)| (PathBuf::from(name), PathBuf::from(named)))
        .collect();
    if is_link(NEW_TERMINAL.0) {
        links.push((NEW_TERMINAL.0.into(), NEW_TERMINAL.1.into()));
    }
    covers.push(Hide {
        path: devices.to_owned(),
        let_in: OF_DEVICES
            .iter()
            .filter(|&&name| !is_link(name))
            .map(|&name| LetIn {
                name: PathBuf::from(name),
                read_only: false,
            })
            .collect(),
        writable: false,
        links,
    });
    Ok(covers)
}

/// Whether what lies at a path outside is there inside under the same name, by
/// these directories of its own and these covers.
fn is_shown(own: &[Own], hidden: &[Hide], path: &Path) -> bool {
    let stays = |top: &Path, let_in: &[LetIn]| {
        !path.starts_with(top)
            || let_in
                .iter()
                .any(|one| path.starts_with(top.join(&one.name)))
    };
    own.iter().all(|one| stays(&one.path, &one.let_in))
        && hidden.iter().all(|one| stays(&one.path, &one.let_in))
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
