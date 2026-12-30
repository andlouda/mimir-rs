use super::why::{said, why, Facts};
use super::*;
use rustix::io::Errno;

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn boxes() -> Boxes {
    let place = |name: &str| match name {
        "HOME" => Some("/nonexistent/u".to_owned()),
        "XDG_RUNTIME_DIR" => Some("/nonexistent/run".to_owned()),
        _ => None,
    };
    Boxes::new(PathBuf::from("/nonexistent/bin/mimir"), place)
}

/// Fails if a place of the core gets lost on the way, if a word of the
/// program is taken for one of the box, or if the program changes.
#[test]
fn the_command_of_a_box_is_read_as_it_was_written() {
    let program = ["/bin/x", "--try", "--", "--tmux", "a b"].map(str::to_owned);
    let line = boxes().command(program.to_vec()).expect("a command");
    assert_eq!(line[..2], ["/nonexistent/bin/mimir", WORD]);
    let read = read(line[2..].iter().map(OsString::from).collect());
    let expected = Asked::Run {
        bases: boxes().bases,
        program: program.iter().map(OsString::from).collect(),
    };
    assert_eq!(read, Some(expected));
}

/// Fails if a box is made of arguments that say something else: a switch
/// nobody knows, a place that is no whole path, or no program at all.
#[test]
fn arguments_that_are_not_said_exactly_so_are_none() {
    for wrong in [
        &["sh"][..],
        &["--"],
        &["--tmux"],
        &["--tmux", "relative", "--", "sh"],
        &["--plain", "--", "sh"],
        &["--first", "/"],
        &["--try", "--", "sh"],
        &[],
    ] {
        assert_eq!(read(words(wrong)), None, "{wrong:?}");
    }
    assert!(matches!(
        read(words(&["--state", "/s", "--try"])),
        Some(Asked::Try { bases }) if bases.state == [PathBuf::from("/s")]
    ));
    assert_eq!(read(words(&["--end", "/"])), Some(Asked::End));
}

/// Fails if a pane that was opened without a box is said to have one: only
/// the first two words count, and only of what tmux says.
#[test]
fn a_session_was_opened_in_a_box_only_if_tmux_started_one() {
    assert!(started_in_a_box("/usr/local/bin/mimir box --state /s -- sh"));
    for other in [
        "",
        "/bin/sh -c 'mimir box -- sh'",
        "/usr/local/bin/mimir mcp",
        "/usr/local/bin/mimir",
        "/usr/local/bin/mimir-hook box",
        "/bin/bash box",
    ] {
        assert!(!started_in_a_box(other), "{other}");
    }
}

/// Fails if a reason is guessed from one sign where another says more.
#[test]
fn the_reason_is_read_from_the_step_and_the_settings_of_the_system() {
    let refused = |step: Step, error: Errno| {
        said(&Refused {
            step,
            error: error.into(),
            path: None,
        })
    };
    let open = Facts::default();
    let restricted = Facts {
        restricted: true,
        ..open
    };
    let off = Facts {
        none_allowed: true,
        ..open
    };
    for (line, facts, reason) in [
        (refused(Step::Namespaces, Errno::NOSPC), open, WhyNoBox::NamespacesOff),
        (refused(Step::Namespaces, Errno::PERM), off, WhyNoBox::NamespacesOff),
        (refused(Step::Namespaces, Errno::PERM), open, WhyNoBox::Policy),
        (refused(Step::Mounts, Errno::ACCESS), restricted, WhyNoBox::Policy),
        (refused(Step::Numbers, Errno::PERM), restricted, WhyNoBox::Policy),
        (refused(Step::Proc, Errno::PERM), open, WhyNoBox::NoProc),
        (refused(Step::Mounts, Errno::ACCESS), open, WhyNoBox::Unknown),
        (refused(Step::Terminal, Errno::NOENT), open, WhyNoBox::Unknown),
        (String::new(), open, WhyNoBox::Unknown),
        ("something else".to_owned(), open, WhyNoBox::Unknown),
    ] {
        assert_eq!(why(&line, &facts), reason, "{line:?} {facts:?}");
    }
}

/// Fails if a setting is read under another name, or if one that is not
/// there counts as a bar.
#[test]
fn the_settings_of_the_system_are_read_by_their_names() {
    let with = |given: &'static str, value: &'static str| {
        Facts::read(move |name| (name == given).then(|| value.to_owned()))
    };
    assert_eq!(Facts::read(|_| None), Facts::default());
    assert!(with("user/max_user_namespaces", "0\n").none_allowed);
    assert!(with("user/max_mnt_namespaces", "0\n").none_allowed);
    assert!(with("user/max_ipc_namespaces", "0\n").none_allowed);
    assert!(!with("user/max_user_namespaces", "64549\n").none_allowed);
    assert!(with("kernel/unprivileged_userns_clone", "0\n").switched_off);
    assert!(!with("kernel/unprivileged_userns_clone", "1\n").switched_off);
    assert!(with("kernel/apparmor_restrict_unprivileged_userns", "1\n").restricted);
    assert!(!with("kernel/apparmor_restrict_unprivileged_userns", "0\n").restricted);
}

/// Fails if a machine whose program cannot even be started counts as one
/// that makes boxes, or if it is asked a second time.
#[test]
fn a_box_that_cannot_be_tried_is_none() {
    let boxes = boxes();
    assert_eq!(boxes.known(), None);
    assert_eq!(boxes.can(), Err(WhyNoBox::Unknown));
    assert_eq!(boxes.known(), Some(Err(WhyNoBox::Unknown)));
}
