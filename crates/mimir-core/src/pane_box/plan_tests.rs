use super::*;

const USER: u32 = 1000;
/// A helper in a directory of the user's.
const HELPER: &str = "/home/u/brew/cellar/tmux";

fn environment(name: &str) -> Option<&'static str> {
    match name {
        "HOME" => Some("/home/u"),
        "XDG_RUNTIME_DIR" => Some("/run/user/1000"),
        "TMUX_TMPDIR" => Some("/home/u/sockets"),
        "XAUTHORITY" => Some("/home/u/x/auth"),
        "DOCKER_HOST" => Some("unix:///home/u/.docker/run/docker.sock"),
        "DBUS_SESSION_BUS_ADDRESS" => Some("unix:path=/home/u/bus,guid=0"),
        "SSH_AUTH_SOCK" => Some("/tmp/ssh-abc/agent.7"),
        _ => None,
    }
}

fn text(name: &str) -> Option<String> {
    environment(name).map(str::to_owned)
}

/// What a directory of the running Mimir is called, and that of one `dev`.
fn names() -> (OsString, OsString) {
    let mimir = Instance::PRODUCTION.data(text).unwrap();
    let dev = Instance::named("dev").unwrap().data(text).unwrap();
    let name = |path: PathBuf| path.file_name().unwrap().to_owned();
    (name(mimir), name(dev))
}

/// What lies in the directories of a made-up machine.
fn machine(directory: &Path) -> Found {
    let (mimir, dev) = names();
    let record = Instance::PRODUCTION.record(text).unwrap();
    let record = record.file_name().unwrap().to_owned();
    let mut planted = mimir.clone();
    planted.push("-x");
    let mut shut = mimir.clone();
    shut.push("-shut");
    Ok(match directory.to_str().unwrap() {
        "/home/u/.local/share" => vec![
            (mimir, What::Directory),
            (record, What::Directory),
            (dev, What::Directory),
            (planted, What::Link),
            (OsString::from(instance::INSTALLATION), What::Directory),
            ("applications".into(), What::Directory),
        ],
        "/home/u/.config" | "/home/u/.local/state" => vec![(mimir, What::Directory)],
        "/run/user/1000" => vec![
            (mimir, What::Directory),
            (shut, What::Directory),
            ("wayland-0".into(), What::Other),
            ("nvim.4711.0".into(), What::Other),
            ("gnupg".into(), What::Directory),
        ],
        _ if directory == Path::new("/run/user/1000").join(&shut) => {
            return Err(io::ErrorKind::PermissionDenied.into())
        }
        _ if directory == Path::new("/run/user/1000").join(&mimir) => vec![
            ("control.sock".into(), What::Other),
            ("hook.sock".into(), What::Other),
            (crate::ssh::CONTROL_DIRECTORY.into(), What::Directory),
            (crate::ssh_keys::RUNTIME_DIRECTORY.into(), What::Directory),
            (crate::remote_hooks::HOST_SOCKETS.into(), What::Directory),
        ],
        _ => Vec::new(),
    })
}

/// The user can change their home, the directory of the login and `/tmp`.
fn changes(directory: &Path) -> bool {
    directory.starts_with("/home/u")
        || directory.starts_with("/run/user/1000")
        || directory == Path::new("/tmp")
}

fn planned_with(
    variable: &dyn Fn(&str) -> Option<OsString>,
    list: &dyn Fn(&Path) -> Found,
) -> Result<Plan, Refused> {
    planned_where(variable, list, &|| Ok(Vec::new()))
}

/// The same on a machine where programs listen at these names.
fn planned_where(
    variable: &dyn Fn(&str) -> Option<OsString>,
    list: &dyn Fn(&Path) -> Found,
    sockets: &dyn Fn() -> io::Result<Vec<PathBuf>>,
) -> Result<Plan, Refused> {
    let unread = |error: io::Error| Refused {
        step: Step::Search,
        error,
        path: None,
    };
    planned_asking(variable, list, &|_| sockets().map_err(unread))
}

/// The same where the search for sockets is this one.
fn planned_asking(
    variable: &dyn Fn(&str) -> Option<OsString>,
    list: &dyn Fn(&Path) -> Found,
    sockets: &dyn Fn(&Question<'_>) -> Result<Vec<PathBuf>, Refused>,
) -> Result<Plan, Refused> {
    let mut bases = Bases::of(|name| variable(name)?.into_string().ok(), USER);
    // Its own program, and a helper that is reached over a link.
    bases.programs = vec!["/home/u/.local/bin/mimir".into(), HELPER.into()];
    bases.links = vec!["/home/u/links/bin/tmux".into()];
    plan(
        &bases,
        &Machine {
            user: USER,
            variable,
            list,
            can_change: &changes,
            sockets,
            names: &|link| {
                (link == Path::new("/run/current-system")).then(|| "/nix/store/x-system".into())
            },
            whole: &|name| {
                (name == Path::new("/etc/resolv.conf")).then(|| "/run/connman/resolv.conf".into())
            },
        },
    )
}

fn planned() -> Plan {
    planned_with(&|name| environment(name).map(OsString::from), &machine).expect("a plan")
}

/// Whether a path outside is seen inside, by the plan alone: what of it a
/// program would find under this name.
fn is_seen(plan: &Plan, path: &str) -> bool {
    let path = Path::new(path);
    let let_in = |top: &Path, let_in: &[LetIn]| {
        let_in
            .iter()
            .any(|one| path.starts_with(top.join(&one.name)))
    };
    let own = plan
        .own
        .iter()
        .all(|own| !path.starts_with(&own.path) || let_in(&own.path, &own.let_in));
    let hidden = plan
        .hide
        .iter()
        .all(|hide| !path.starts_with(&hide.path) || let_in(&hide.path, &hide.let_in));
    own && hidden
}

fn hides(plan: &Plan, path: impl AsRef<Path>) -> bool {
    plan.hide.iter().any(|one| one.path == path.as_ref())
}

/// The rule for shared places: what nobody named is not there. Fails if
/// `/tmp`, `/dev/shm` or the directory of the login is given by what is
/// hidden again, or if more is let in.
#[test]
fn of_the_shared_places_only_what_is_named_is_there() {
    let plan = planned();
    for path in [
        "/tmp/anything",
        "/tmp/tmux-1000/default",
        "/tmp/.X11-unix/X0",
        "/tmp/ssh-other/agent.1",
        "/dev/shm/anything",
        "/run/user/1000/bus",
        "/run/user/1000/systemd/private",
        "/run/user/1000/wayland-0",
        "/run/user/1000/pipewire-0",
        "/run/user/1000/nvim.4711.0",
        "/run/user/1000/docker.sock",
        "/run/user/1000/podman/podman.sock",
        "/run/user/1000/keyring/control",
        "/run/user/1000/anything-of-tomorrow",
    ] {
        assert!(!is_seen(&plan, path), "{path} is seen");
    }
    for path in ["/run/user/1000/gnupg/S.gpg-agent", "/tmp/ssh-abc/agent.7"] {
        assert!(is_seen(&plan, path), "{path} is not let in");
    }
    // And nothing let in there can be replaced from inside.
    for one in plan.own.iter().flat_map(|own| &own.let_in) {
        assert!(one.read_only, "{one:?}");
    }
    let login = plan.hide.iter().find(|one| one.writable).unwrap();
    assert_eq!(login.path, Path::new("/run/user/1000"));
    assert!(login.let_in.iter().all(|one| one.read_only));
}

/// Fails if the socket of the agent is let in where the pane is not given it,
/// or if one in the directory of the login is not found.
#[test]
fn the_agent_of_ssh_is_let_in_only_where_the_pane_has_it() {
    let with = |socket: Option<&'static str>| {
        planned_with(
            &|name| match name {
                "SSH_AUTH_SOCK" => socket.map(OsString::from),
                _ => environment(name).map(OsString::from),
            },
            &machine,
        )
        .unwrap()
    };
    assert!(!is_seen(&with(None), "/tmp/ssh-abc/agent.7"));
    let in_login = "/run/user/1000/keyring/ssh";
    assert!(is_seen(&with(Some(in_login)), in_login));
    assert!(!is_seen(&with(None), in_login));
    // Not a whole shared directory, whatever the variable says.
    for whole in ["/tmp", "/run/user/1000", "relative"] {
        assert!(!is_seen(&with(Some(whole)), "/tmp/anything"));
        assert!(!is_seen(&with(Some(whole)), "/run/user/1000/bus"));
    }
}

/// Finding N1: the agent of GnuPG as the agent of `ssh`. Fails if its socket is
/// put in once more where its directory is there already: the box then fails.
#[test]
fn a_socket_in_a_directory_that_is_let_in_is_not_put_in_twice() {
    let socket = "/run/user/1000/gnupg/S.gpg-agent.ssh";
    let variable = |name: &str| match name {
        "SSH_AUTH_SOCK" => Some(OsString::from(socket)),
        _ => environment(name).map(OsString::from),
    };
    let plan = planned_with(&variable, &machine).unwrap();
    assert!(is_seen(&plan, socket));
    let login = plan.hide.iter().find(|one| one.writable).unwrap();
    let in_gnupg = login
        .let_in
        .iter()
        .filter(|one| one.name.starts_with("gnupg"));
    assert_eq!(in_gnupg.count(), 1, "{:?}", login.let_in);
}

/// Fails if what is only read is left out where it lies in something that can
/// be written: a program could then put its own in the place of the socket.
#[test]
fn what_is_only_read_stays_so_in_a_home_that_can_be_written() {
    let variable = |name: &str| match name {
        "HOME" => Some(OsString::from("/tmp/guest")),
        "SSH_AUTH_SOCK" => Some(OsString::from("/tmp/guest/.ssh/agent")),
        _ => None,
    };
    let plan = planned_with(&variable, &|_: &Path| Ok(Vec::new())).unwrap();
    let names: Vec<_> = plan.own[0]
        .let_in
        .iter()
        .map(|one| (one.name.to_str().unwrap(), one.read_only))
        .filter(|(name, _)| name.starts_with("guest"))
        .collect();
    assert_eq!(names, [("guest", false), ("guest/.ssh/agent", true)]);
}

/// Fails if a home below `/tmp` (a test, a guest) is taken away with it.
#[test]
fn a_home_below_tmp_stays_the_home() {
    let variable = |name: &str| match name {
        "HOME" => Some(OsString::from("/tmp/guest")),
        _ => None,
    };
    let plan = planned_with(&variable, &|_: &Path| Ok(Vec::new())).unwrap();
    assert!(is_seen(&plan, "/tmp/guest/project"));
    assert!(!is_seen(&plan, "/tmp/other"));
    let mut let_in = plan.own[0].let_in.iter();
    let home = let_in.find(|one| one.name == Path::new("guest"));
    assert!(!home.unwrap().read_only);
}

/// Fails if another way out of the box is left open.
#[test]
fn what_leads_to_another_pane_or_out_of_the_box_is_hidden() {
    let plan = planned();
    for path in [
        "/home/u/sockets/tmux-1000",
        "/home/u/bus",
        "/home/u/x/auth",
        "/home/u/.Xauthority",
        "/run/docker.sock",
        "/var/run/docker.sock",
        "/run/screen",
        "/home/u/.docker/run/docker.sock",
        "/dev/input",
    ] {
        assert!(hides(&plan, path), "{path} is seen");
    }
}

/// Fails if a directory of a Mimir (the running one or another instance) is
/// left out, if more of one stays than its page of hooks and its keys, if
/// anything of the record stays, or if what stays can be changed.
#[test]
fn of_mimir_only_what_the_programs_of_a_pane_read_is_seen() {
    let plan = planned();
    let mimir = Instance::PRODUCTION;
    let dev = Instance::named("dev").unwrap();
    let kept = |path: Option<PathBuf>| -> Vec<PathBuf> {
        let path = path.unwrap();
        let found = plan.hide.iter().find(|one| one.path == path);
        let found = found.unwrap_or_else(|| panic!("{path:?} is seen"));
        assert!(!found.writable && found.let_in.iter().all(|one| one.read_only));
        found.let_in.iter().map(|one| one.name.clone()).collect()
    };
    assert_eq!(kept(mimir.data(text)), [Path::new("claude")]);
    assert_eq!(kept(dev.data(text)), [Path::new("claude")]);
    assert_eq!(
        kept(mimir.configuration(text)),
        [Path::new(crate::client_keys::KEY_DIRECTORY)]
    );
    assert!(kept(mimir.state(text)).is_empty());
    assert!(kept(mimir.record(text)).is_empty());
    let data = mimir.data(text).unwrap();
    assert!(!hides(&plan, data.with_file_name("applications")));
}

/// Findings A1 and N2. Fails if a program that is started outside, a helper
/// among them, or the installation can be changed from inside.
#[test]
fn what_is_started_outside_is_only_read_inside() {
    let plan = planned();
    let installation = Instance::PRODUCTION
        .data(text)
        .unwrap()
        .with_file_name(instance::INSTALLATION);
    let mimir = Path::new("/home/u/.local/bin/mimir");
    for path in [mimir, Path::new(HELPER), &installation] {
        assert!(plan.read_only.iter().any(|one| one == path), "{path:?}");
        assert!(!hides(&plan, path));
    }
}

/// Finding A4. Fails if a directory above a place of the plan can be renamed
/// inside, if one is held before the one above it, or if one the user cannot
/// move is held for nothing.
#[test]
fn every_way_to_a_place_is_held_from_the_outside_in() {
    let plan = planned();
    let at = |path: &str| plan.hold.iter().position(|one| one == Path::new(path));
    for (outer, inner) in [
        ("/home/u/.local", "/home/u/.local/share"),
        ("/home/u/.local", "/home/u/.local/bin"),
        ("/home/u/.local", "/home/u/.local/state"),
        // A helper, and the link that leads to it (finding N2).
        ("/home/u/brew", "/home/u/brew/cellar"),
        ("/home/u/links", "/home/u/links/bin"),
    ] {
        assert!(at(outer).unwrap() < at(inner).unwrap(), "{outer} {inner}");
    }
    assert!(at("/home/u/.config").is_some() && at("/home/u/sockets").is_some());
    // Their own directories are the administrator's.
    for fixed in [
        "/",
        "/home",
        "/home/u",
        "/run",
        "/run/user",
        "/run/user/1000",
    ] {
        assert_eq!(at(fixed), None, "{fixed}");
    }
}

/// Finding A5. Fails if a link anybody can lay hides what it leads to, if a
/// directory that is shut stops every box, or if a link that is the running
/// Mimir's own directory is not followed.
#[test]
fn nothing_laid_beside_mimirs_directories_changes_what_a_box_is() {
    let plan = planned();
    let (mimir, _) = names();
    let mut planted = mimir.clone();
    planted.push("-x");
    assert!(!hides(
        &plan,
        Path::new("/home/u/.local/share").join(planted)
    ));
    let mut shut = mimir.clone();
    shut.push("-shut");
    let shut = Path::new("/run/user/1000").join(shut);
    assert!(!is_seen(&plan, shut.to_str().unwrap()));

    let linked = |directory: &Path| {
        let own = directory == Path::new("/home/u/.local/share");
        Ok(own
            .then(|| (mimir.clone(), What::Link))
            .into_iter()
            .collect())
    };
    let variable = |name: &str| environment(name).map(OsString::from);
    let plan = planned_with(&variable, &linked).unwrap();
    assert!(hides(&plan, Instance::PRODUCTION.data(text).unwrap()));
}

/// Fails if the directory of the sockets is not let in, if it can be written
/// into (finding A3: a program would listen in Mimir's place), or if what
/// lies in directories beside the sockets is seen.
///
/// Mimir's own way to a host is a socket: whoever reaches it opens a session
/// there without any proof (`ssh -S`), outside every box, or speaks for the
/// host in its hooks.
#[test]
fn the_sockets_are_there_to_connect_and_the_ways_to_hosts_are_not() {
    let plan = planned();
    let sockets = Instance::PRODUCTION.runtime(text).unwrap();
    let inside = |name: &str| sockets.join(name).to_str().unwrap().to_owned();
    for name in ["control.sock", "hook.sock", "made-after-a-restart.sock"] {
        assert!(is_seen(&plan, &inside(name)), "{name}");
    }
    let of_hosts =
        crate::remote_hooks::sockets_of_hosts(&sockets.join(crate::hook_server::SOCKET_NAME));
    assert_eq!(
        of_hosts.unwrap(),
        sockets.join(crate::remote_hooks::HOST_SOCKETS)
    );
    let made = crate::pane_box::Boxes::new("/x/mimir".into(), text).make;
    for name in [
        crate::ssh::CONTROL_DIRECTORY,
        crate::ssh_keys::RUNTIME_DIRECTORY,
        crate::remote_hooks::HOST_SOCKETS,
    ] {
        // Covered after its directory was let in.
        let login = plan.hide.iter().position(|one| one.writable);
        let own = plan
            .hide
            .iter()
            .position(|one| one.path == sockets.join(name));
        assert!(login.unwrap() < own.expect(name), "{name}");
        // And there before the first box, or it would not be hidden.
        assert!(made.contains(&sockets.join(name)), "{name}");
    }
}

/// Fails if a directory that is there and cannot be read counts as one with
/// nothing in it.
#[test]
fn a_directory_that_cannot_be_read_makes_no_plan() {
    let list = |_: &Path| -> Found { Err(io::ErrorKind::PermissionDenied.into()) };
    let variable = |name: &str| environment(name).map(OsString::from);
    let refused = planned_with(&variable, &list).expect_err("no plan");
    // And the refusal names one: without it nobody knows what to open.
    assert_eq!(refused.step, Step::Hide);
    assert!(refused.path.is_some());
}

/// Fails if what the box itself sees in its environment takes the place of
/// what the core said, or the other way round.
#[test]
fn the_places_of_two_environments_count_together() {
    let one = Bases::of(text, USER);
    let other = Bases::of(
        |name| (name == "HOME").then(|| "/home/other".to_owned()),
        USER,
    );
    let both = one.clone().and(other.clone());
    for path in one.entries.iter().chain(&other.entries) {
        assert!(both.entries.contains(path));
    }
    assert_eq!(one.clone().and(one.clone()), one);
}

/// The class behind the system bus, LXD, Incus and libvirt ("Warum die Box ab
/// Werk noch aus ist"). Fails if `/run` is given by what is hidden again, so
/// that the next service nobody thought of is seen: take the cover on `RUN`
/// out of `of_the_machine`, or put a name into `OF_RUN`.
#[test]
fn of_the_services_of_the_machine_only_what_is_named_is_there() {
    let plan = planned();
    for path in [
        "/run/dbus/system_bus_socket",
        "/run/libvirt/libvirt-sock",
        "/run/incus/unix.socket",
        "/run/lxd-installer.socket",
        "/run/pcscd/pcscd.comm",
        "/run/snapd.socket",
        "/run/cups/cups.sock",
        "/run/containerd/containerd.sock",
        "/run/systemd/private",
        "/run/systemd/journal/socket",
        "/run/user/1001/bus",
        "/run/live/overlay/rw/home/u",
        "/run/secrets/anything",
        "/run/a-service-of-tomorrow.sock",
        // The directories: a service that starts later makes its socket in
        // one that is covered already (finding M5).
        "/var/lib/lxd/unix.socket",
        "/var/lib/lxd/a-name-of-tomorrow",
        "/var/lib/incus/unix.socket",
        "/var/snap/lxd/common/lxd/unix.socket.user",
        "/var/lib/libvirt/qemu/anything",
    ] {
        assert!(!is_seen(&plan, path), "{path} is seen");
    }
    for path in [
        "/run/systemd/resolve/stub-resolv.conf",
        "/run/avahi-daemon/socket",
        "/run/media/u/stick/file",
        // Where the file with the servers for names really lies.
        "/run/connman/resolv.conf",
        "/run/user/1000/gnupg/S.gpg-agent",
    ] {
        assert!(is_seen(&plan, path), "{path} is not let in");
    }
    assert!(!is_seen(&plan, "/run/connman/anything-else"));
    // Before the directory of the login, which is let in and then covered
    // itself: the other way round the list of the login would be gone.
    let at = |path: &str| plan.hide.iter().position(|one| one.path == Path::new(path));
    assert!(at("/run").unwrap() < at("/run/user/1000").unwrap());
    let run = &plan.hide[at("/run").unwrap()];
    assert!(!run.writable);
    // Only what the user is to write stays to be written.
    for one in &run.let_in {
        let written = ["user/1000", "media", "wrappers", "setuid-programs", "privileged"];
        let is_written = written.iter().any(|name| one.name == Path::new(name));
        assert_eq!(one.read_only, !is_written, "{one:?}");
    }
}

/// Fails if the programs of a system that lie behind a link in `/run` (NixOS)
/// are gone in a box, if any other link there is made anew, or if the older
/// name of the directory is covered where it is the same directory.
#[test]
fn links_to_the_programs_of_the_system_are_made_anew() {
    let list = |directory: &Path| -> Found {
        match directory.to_str().unwrap() {
            "/run" => Ok(vec![
                ("current-system".into(), What::Link),
                ("shm".into(), What::Link),
                ("booted-system".into(), What::Directory),
            ]),
            "/var" => Ok(vec![("run".into(), What::Link)]),
            _ => machine(directory),
        }
    };
    let variable = |name: &str| environment(name).map(OsString::from);
    let plan = planned_with(&variable, &list).unwrap();
    let run = plan.hide.iter().find(|one| one.path == Path::new("/run"));
    assert_eq!(
        run.unwrap().links,
        [(
            PathBuf::from("current-system"),
            PathBuf::from("/nix/store/x-system")
        )]
    );
    assert!(!hides(&plan, "/var/run"));

    // An older system: the directory under its older name is one of its own.
    let list = |directory: &Path| -> Found {
        match directory.to_str().unwrap() {
            "/var" => Ok(vec![("run".into(), What::Directory)]),
            _ => machine(directory),
        }
    };
    let plan = planned_with(&variable, &list).unwrap();
    assert!(hides(&plan, "/var/run"));
    assert!(!is_seen(&plan, "/var/run/dbus/system_bus_socket"));
    assert!(is_seen(&plan, "/var/run/nscd/socket"));
}

/// Fails if the devices are given by what is hidden again (a hardware key, a
/// serial line or what is plugged in tomorrow is then there), if one that
/// every program needs is gone or closed to be only read, or if the links
/// every program expects are missing: take the cover on `DEVICES` out of
/// `of_the_machine`.
#[test]
fn of_the_devices_only_what_every_program_needs_is_there() {
    let plan = planned();
    for path in [
        "/dev/hidraw0",
        "/dev/bus/usb/001/004",
        "/dev/ttyUSB0",
        "/dev/ttyACM0",
        "/dev/input/event3",
        "/dev/uinput",
        "/dev/sda",
        "/dev/video0",
        "/dev/snd/controlC0",
        "/dev/mqueue/anything",
        "/dev/kvm",
        "/dev/a-device-of-tomorrow",
    ] {
        assert!(!is_seen(&plan, path), "{path} is seen");
    }
    for path in ["/dev/null", "/dev/urandom", "/dev/tty", "/dev/ptmx", "/dev/pts/0"] {
        assert!(is_seen(&plan, path), "{path} is not let in");
    }
    let devices = plan.hide.iter().find(|one| one.path == Path::new("/dev"));
    let devices = devices.unwrap();
    assert!(!devices.writable);
    // A mount that is only read opens no device.
    assert!(devices.let_in.iter().all(|one| !one.read_only));
    let names: Vec<_> = devices.links.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(
        names,
        ["fd", "stdin", "stdout", "stderr"].map(PathBuf::from)
    );

    // Where the device for new terminals is a link (in a container), it is
    // made as one and not looked for as a device.
    let list = |directory: &Path| -> Found {
        match directory.to_str().unwrap() {
            "/dev" => Ok(vec![("ptmx".into(), What::Link), ("null".into(), What::Other)]),
            _ => machine(directory),
        }
    };
    let variable = |name: &str| environment(name).map(OsString::from);
    let plan = planned_with(&variable, &list).unwrap();
    let devices = plan.hide.iter().find(|one| one.path == Path::new("/dev"));
    let devices = devices.unwrap();
    assert!(devices.let_in.iter().all(|one| one.name != Path::new("ptmx")));
    assert!(devices
        .links
        .contains(&(PathBuf::from("ptmx"), PathBuf::from("pts/ptmx"))));
}

/// The rule for whoever listens: what is not let in is covered, wherever it
/// lies. Fails if a socket in the home or of a service is left reachable, if
/// one a pane needs is covered, or if a variable that names a whole directory
/// lets everything below it in: take `is_let_in` out of `plan`.
#[test]
fn whoever_listens_and_is_not_let_in_is_covered() {
    let sockets = Instance::PRODUCTION.runtime(text).unwrap();
    let control = sockets.join("control.sock");
    let listening = move || -> io::Result<Vec<PathBuf>> {
        Ok(vec![
            "/home/u/.cache/nvim/server.sock".into(),
            "/var/lib/sss/pipes/private/sbus".into(),
            "/home/u/.gnupg/S.gpg-agent".into(),
            "/home/u/.gnupg/planted".into(),
            "/home/u/.gnupg/deeper/S.gpg-agent".into(),
            "/run/user/1000/gnupg/d.abc/S.gpg-agent".into(),
            "/tmp/ssh-abc/agent.7".into(),
            "/tmp/ssh-abc/agent.8".into(),
            control.clone(),
        ])
    };
    let variable = |name: &str| environment(name).map(OsString::from);
    let plan = planned_where(&variable, &machine, &listening).unwrap();
    let covered: Vec<&str> = plan.sockets.iter().map(|one| one.to_str().unwrap()).collect();
    assert_eq!(
        covered,
        [
            "/home/u/.cache/nvim/server.sock",
            "/var/lib/sss/pipes/private/sbus",
            "/home/u/.gnupg/planted",
            "/home/u/.gnupg/deeper/S.gpg-agent",
            "/tmp/ssh-abc/agent.8",
        ]
    );

    // A variable that names everything lets nothing more in.
    let everything = |name: &str| match name {
        "SSH_AUTH_SOCK" | "GNUPGHOME" => Some(OsString::from("/")),
        _ => environment(name).map(OsString::from),
    };
    let plan = planned_where(&everything, &machine, &listening).unwrap();
    assert!(plan
        .sockets
        .contains(&PathBuf::from("/home/u/.cache/nvim/server.sock")));
    assert!(plan
        .sockets
        .contains(&PathBuf::from("/var/lib/sss/pipes/private/sbus")));

    // Where the system does not say who listens, no box is made.
    let unknown = || -> io::Result<Vec<PathBuf>> { Err(io::ErrorKind::NotFound.into()) };
    assert!(planned_where(&variable, &machine, &unknown).is_err());
}

/// Finding M2. Fails if a socket through which names of machines and users
/// are looked up is covered (`.local` names, users of a directory service), or
/// if one that lies beside it and does more is let in: take `LOOK_UP_NAMES`
/// out of `plan`, or let their directories in.
#[test]
fn what_looks_up_names_is_let_in_by_its_own_name_and_nothing_beside_it() {
    let needed = [
        "/run/systemd/resolve/io.systemd.Resolve",
        "/run/avahi-daemon/socket",
        "/run/nscd/socket",
        "/run/systemd/userdb/io.systemd.Multiplexer",
        "/run/systemd/userdb/io.systemd.DynamicUser",
        "/run/systemd/userdb/io.systemd.Home",
        "/var/lib/sss/pipes/nss",
    ];
    let beside = [
        "/run/systemd/resolve/io.systemd.Resolve.Monitor",
        "/run/systemd/userdb/planted",
        "/var/lib/sss/pipes/pam",
        "/var/lib/sss/pipes/ssh",
        "/var/lib/sss/pipes/private/pam",
    ];
    let older = ["/var/run/nscd/socket", "/var/run/avahi-daemon/socket"];
    let listening = move || -> io::Result<Vec<PathBuf>> {
        let all = needed.iter().chain(&beside).chain(&older);
        Ok(all.map(PathBuf::from).collect())
    };
    let variable = |name: &str| environment(name).map(OsString::from);
    let plan = planned_where(&variable, &machine, &listening).unwrap();
    assert_eq!(plan.sockets, beside.map(PathBuf::from));
    // And no cover hides what is let in.
    for name in needed {
        assert!(is_seen(&plan, name), "{name}");
    }
}

/// Finding H1. Fails if the search is not told what the box shows: it would
/// look through what is covered, or not through what is there. And if `~/.ssh`
/// is not looked through in any case.
#[test]
fn the_search_for_sockets_is_told_what_the_box_shows() {
    let variable = |name: &str| environment(name).map(OsString::from);
    let data = Instance::PRODUCTION.data(text).unwrap();
    let asked = std::cell::Cell::new(false);
    let search = |question: &Question<'_>| -> Result<Vec<PathBuf>, Refused> {
        assert_eq!(question.always, [PathBuf::from("/home/u/.ssh")]);
        for shown in [
            "/home/u",
            "/home/u/.ssh",
            "/var/lib/sss/pipes",
            "/run/systemd/userdb",
            "/run/user/1000/gnupg",
        ] {
            assert!((question.is_shown)(Path::new(shown)), "{shown}");
        }
        for hidden in ["/tmp/x", "/dev/shm", "/run/dbus", "/var/lib/lxd"] {
            assert!(!(question.is_shown)(Path::new(hidden)), "{hidden}");
        }
        assert!(!(question.is_shown)(&data));
        asked.set(true);
        Ok(vec!["/home/u/.ssh/cm-host".into()])
    };
    let plan = planned_asking(&variable, &machine, &search).unwrap();
    assert!(asked.get());
    assert_eq!(plan.sockets, [Path::new("/home/u/.ssh/cm-host")]);
}

/// Fails if what is let in is compared by one name only where the way to it
/// leads over a link: what listens is found under its real name, and the
/// agent of `ssh` would be covered.
#[test]
fn what_is_let_in_is_let_in_under_its_real_name_too() {
    let variable = |name: &str| match name {
        "HOME" => Some(OsString::from("/home/u")),
        "SSH_AUTH_SOCK" => Some(OsString::from("/home/u/run/agent")),
        _ => None,
    };
    let bases = Bases::of(|name| variable(name)?.into_string().ok(), USER);
    let plan = plan(
        &bases,
        &Machine {
            user: USER,
            variable: &variable,
            list: &|_: &Path| Ok(Vec::new()),
            can_change: &changes,
            sockets: &|_| Ok(vec!["/data/u/run/agent".into(), "/data/u/run/other".into()]),
            names: &|_| None,
            whole: &|name| (name == Path::new("/home/u/run")).then(|| "/data/u/run".into()),
        },
    );
    assert_eq!(plan.unwrap().sockets, [Path::new("/data/u/run/other")]);
}

/// Finding M5. Fails if the guard is not told who may be reached wherever its
/// socket lies: the agent of `ssh` in the home, the agents of GnuPG, and what
/// looks up names; or if it is told of more than these.
#[test]
fn the_guard_is_told_who_may_be_reached_by_its_name() {
    let variable = |name: &str| match name {
        "SSH_AUTH_SOCK" => Some(OsString::from("/home/u/.ssh/agent/s.1")),
        "GNUPGHOME" => Some(OsString::from("/home/u/keys")),
        other => environment(other).map(OsString::from),
    };
    let plan = planned_with(&variable, &machine).expect("a plan");
    let has = |name: &str, begins: bool| {
        plan.by_name
            .iter()
            .any(|one| one.name == Path::new(name) && one.begins == begins)
    };
    assert!(has("/home/u/.ssh/agent/s.1", false));
    assert!(has("/home/u/.gnupg/S.", true));
    assert!(has("/home/u/keys/S.", true));
    for name in LOOK_UP_NAMES {
        assert!(has(name, false), "{name}");
    }
    // Nothing else of the home.
    let others = plan.by_name.iter().filter(|one| {
        let known = ["/home/u/.ssh/agent/s.1", "/home/u/.gnupg/S.", "/home/u/keys/S."];
        one.name.starts_with("/home") && !known.iter().any(|name| one.name == Path::new(name))
    });
    assert_eq!(others.count(), 0);
    // Finding L4: only directories that are for panes let their sockets in.
    let answers = |at: &Path| plan.answers.iter().any(|one| at.starts_with(one));
    assert!(answers(&Instance::PRODUCTION.runtime(text).unwrap().join("control.sock")));
    assert!(answers(Path::new("/run/user/1000/gnupg/S.gpg-agent")));
    for beside in ["/run/systemd/userdb/x", "/run/systemd/resolve/x", "/run/user/1000/bus"] {
        assert!(!answers(Path::new(beside)), "{beside}");
    }
    // `S.` is the beginning of a name in that directory, no directory.
    let of_gnupg = plan.by_name.iter().find(|one| one.begins).expect("one");
    assert!(of_gnupg.name.to_str().is_some_and(|name| name.ends_with("/S.")));
}
