//! Whom a box may reach by name: what of the listeners and of the services
//! that look up names the plan covers and lets in.

use super::*;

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
    let covered: Vec<&str> = plan
        .sockets
        .iter()
        .map(|one| one.to_str().unwrap())
        .collect();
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
        let known = [
            "/home/u/.ssh/agent/s.1",
            "/home/u/.gnupg/S.",
            "/home/u/keys/S.",
        ];
        one.name.starts_with("/home") && !known.iter().any(|name| one.name == Path::new(name))
    });
    assert_eq!(others.count(), 0);
    // Finding L4: only directories that are for panes let their sockets in.
    let answers = |at: &Path| plan.answers.iter().any(|one| at.starts_with(one));
    assert!(answers(
        &Instance::PRODUCTION
            .runtime(text)
            .unwrap()
            .join("control.sock")
    ));
    assert!(answers(Path::new("/run/user/1000/gnupg/S.gpg-agent")));
    for beside in [
        "/run/systemd/userdb/x",
        "/run/systemd/resolve/x",
        "/run/user/1000/bus",
    ] {
        assert!(!answers(Path::new(beside)), "{beside}");
    }
    // `S.` is the beginning of a name in that directory, no directory.
    let of_gnupg = plan.by_name.iter().find(|one| one.begins).expect("one");
    assert!(of_gnupg
        .name
        .to_str()
        .is_some_and(|name| name.ends_with("/S.")));
}
