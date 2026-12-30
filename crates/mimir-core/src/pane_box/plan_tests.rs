use super::*;

const USER: u32 = 1000;

fn environment(name: &str) -> Option<&'static str> {
    match name {
        "HOME" => Some("/home/u"),
        "XDG_RUNTIME_DIR" => Some("/run/user/1000"),
        "TMUX_TMPDIR" => Some("/home/u/tmp"),
        "XAUTHORITY" => Some("/run/user/1000/xauth_x"),
        "DOCKER_HOST" => Some("unix:///home/u/.docker/run/docker.sock"),
        "DBUS_SESSION_BUS_ADDRESS" => Some("unix:path=/home/u/bus,guid=0"),
        _ => None,
    }
}

/// What lies in the directories of a made-up machine.
fn machine(directory: &Path) -> io::Result<Vec<(OsString, bool)>> {
    let (data, record) = (
        Instance::PRODUCTION.data(|name| environment(name).map(str::to_owned)),
        Instance::PRODUCTION.record(|name| environment(name).map(str::to_owned)),
    );
    let name = |path: &Path| path.file_name().unwrap().to_owned();
    let (data, record) = (data.unwrap(), record.unwrap());
    let dev = {
        let mut dev = name(&data);
        dev.push("-dev");
        dev
    };
    Ok(match directory.to_str().unwrap() {
        "/home/u/.local/share" => vec![
            (name(&data), true),
            (name(&record), true),
            (dev, true),
            (OsString::from(instance::INSTALLATION), true),
            ("applications".into(), true),
        ],
        "/home/u/.config" | "/home/u/.local/state" => vec![(name(&data), true)],
        "/run/user/1000" => vec![
            (name(&data), true),
            ("wayland-0".into(), false),
            ("gnupg".into(), true),
        ],
        place if directory.starts_with("/run/user/1000") && place.ends_with(name(&data).to_str().unwrap()) => {
            vec![
                ("control.sock".into(), false),
                ("hook.sock".into(), false),
                (crate::ssh::CONTROL_DIRECTORY.into(), true),
                (crate::ssh_keys::RUNTIME_DIRECTORY.into(), true),
                (crate::remote_hooks::HOST_SOCKETS.into(), true),
            ]
        }
        _ => Vec::new(),
    })
}

fn planned() -> Vec<Hide> {
    let bases = Bases::of(|name| environment(name).map(str::to_owned), USER);
    plan(
        &bases,
        |name| environment(name).map(OsString::from),
        USER,
        &machine,
    )
    .expect("a plan")
}

fn hides(hide: &[Hide], path: impl AsRef<Path>) -> bool {
    hide.iter().any(|one| one.path == path.as_ref())
}

/// Fails if the socket directory of a tmux server, the bus, systemd, a
/// display or an engine for containers is left out of the plan.
#[test]
fn what_leads_to_another_pane_or_out_of_the_box_is_hidden() {
    let hide = planned();
    for path in [
        "/tmp/tmux-1000",
        "/home/u/tmp/tmux-1000",
        "/run/user/1000/bus",
        "/run/user/1000/systemd",
        "/home/u/bus",
        "/run/user/1000/wayland-0",
        "/tmp/.X11-unix",
        "/run/user/1000/xauth_x",
        "/home/u/.Xauthority",
        "/run/docker.sock",
        "/var/run/docker.sock",
        "/run/user/1000/docker.sock",
        "/run/user/1000/podman",
        "/home/u/.docker/run/docker.sock",
        "/dev/input",
    ] {
        assert!(hides(&hide, path), "{path} is seen");
    }
    assert!(!hides(&hide, "/run/user/1000/gnupg"));
    assert!(!hides(&hide, "/run/user/1000"));
}

/// Fails if a directory of a Mimir (the running one or another instance) is
/// left out, if more of one stays than its page of hooks and its keys, or if
/// anything of the record stays.
#[test]
fn of_mimir_only_what_the_programs_of_a_pane_read_is_seen() {
    let hide = planned();
    let variable = |name: &str| environment(name).map(str::to_owned);
    let mimir = Instance::PRODUCTION;
    let dev = Instance::named("dev").unwrap();
    let kept = |path: Option<PathBuf>| {
        let path = path.unwrap();
        let found = hide.iter().find(|one| one.path == path);
        found.unwrap_or_else(|| panic!("{path:?} is seen")).keep.clone()
    };
    assert_eq!(kept(mimir.data(variable)), ["claude"]);
    assert_eq!(kept(dev.data(variable)), ["claude"]);
    assert_eq!(
        kept(mimir.configuration(variable)),
        [crate::client_keys::KEY_DIRECTORY]
    );
    assert!(kept(mimir.state(variable)).is_empty());
    assert!(kept(mimir.record(variable)).is_empty());
    let data = mimir.data(variable).unwrap();
    assert!(!hides(&hide, data.with_file_name(instance::INSTALLATION)));
    assert!(!hides(&hide, data.with_file_name("applications")));
}

/// Fails if the directory of the sockets is hidden (a Mimir that is started
/// anew would not be found), or if what lies in directories in it is not.
#[test]
fn the_sockets_stay_and_the_shared_connections_do_not() {
    let hide = planned();
    let sockets = Instance::PRODUCTION
        .runtime(|name| environment(name).map(str::to_owned))
        .unwrap();
    assert!(!hides(&hide, &sockets));
    assert!(!hides(&hide, sockets.join("control.sock")));
    assert!(hides(&hide, sockets.join(crate::ssh::CONTROL_DIRECTORY)));
    assert!(hides(&hide, sockets.join(crate::ssh_keys::RUNTIME_DIRECTORY)));
}

/// Mimir's own way to a host is a socket: whoever reaches it opens a session
/// there without any proof (`ssh -S`), outside every box, or speaks for the
/// host in its hooks.
///
/// Fails if the core puts either kind where the box does not hide it: take
/// the loop over the directories beside the sockets out of `plan.rs`, or put
/// the sockets of hosts beside `hook.sock` again (`remote_hooks.rs`).
#[test]
fn no_box_reaches_a_connection_to_a_host() {
    let hide = planned();
    let variable = |name: &str| environment(name).map(str::to_owned);
    let sockets = Instance::PRODUCTION.runtime(variable).unwrap();
    let covered = |path: &Path| hide.iter().any(|one| path.starts_with(&one.path));
    // As `CoreOptions::from_environment` hands it to every `ssh`
    // (`ControlPath` is a file in it).
    assert!(covered(&sockets.join(crate::ssh::CONTROL_DIRECTORY).join("x")));
    let of_hosts =
        crate::remote_hooks::sockets_of_hosts(&sockets.join(crate::hook_server::SOCKET_NAME));
    assert!(covered(&of_hosts.unwrap().join("hook-0-1.sock")));
    // Both are there before the first box, or it would not hide them.
    let made = crate::pane_box::Boxes::new("/x/mimir".into(), variable).make;
    for name in [
        crate::ssh::CONTROL_DIRECTORY,
        crate::ssh_keys::RUNTIME_DIRECTORY,
        crate::remote_hooks::HOST_SOCKETS,
    ] {
        assert!(made.contains(&sockets.join(name)), "{name}");
    }
}

/// Fails if a directory that is there and cannot be read counts as one with
/// nothing in it.
#[test]
fn a_directory_that_cannot_be_read_makes_no_plan() {
    let bases = Bases::of(|name| environment(name).map(str::to_owned), USER);
    let list = |_: &Path| -> io::Result<Vec<(OsString, bool)>> {
        Err(io::ErrorKind::PermissionDenied.into())
    };
    assert!(plan(&bases, |_| None, USER, &list).is_err());
}

/// Fails if the socket of a server Mimir was told to use elsewhere takes its
/// whole directory along, or is not hidden.
#[test]
fn a_server_elsewhere_has_its_socket_hidden_alone() {
    let bases = Bases {
        tmux: vec![PathBuf::from("/srv/x/server")],
        ..Bases::default()
    };
    let hide = plan(&bases, |_| None, USER, &|_: &Path| Ok(Vec::new())).unwrap();
    assert!(hides(&hide, "/srv/x/server") && !hides(&hide, "/srv/x"));
}

/// Fails if what the box itself sees in its environment takes the place of
/// what the core said, or the other way round.
#[test]
fn the_places_of_two_environments_count_together() {
    let one = Bases::of(|name| environment(name).map(str::to_owned), USER);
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
