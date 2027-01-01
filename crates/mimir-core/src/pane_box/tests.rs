use super::why::{said, why, Facts};
use super::*;
use mimir_box::Step;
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

/// Boxes with a file for their program, in a directory with a home beside it.
fn with_a_program() -> (Boxes, tempfile::TempDir) {
    let place = tempfile::tempdir().unwrap();
    let program = place.path().join("mimir");
    std::fs::write(&program, "one").unwrap();
    let home = place.path().join("home").to_str().unwrap().to_owned();
    let boxes = Boxes::new(program, |name| (name == "HOME").then(|| home.clone()));
    (boxes, place)
}

/// Finding A1. Fails if a file that was laid at the path of the program is
/// started, or if one that is gone is taken for a machine that cannot.
#[test]
fn another_program_at_the_same_path_makes_no_box() {
    let (boxes, _place) = with_a_program();
    let sh = || vec!["sh".to_owned()];
    assert!(boxes.command(sh()).is_ok());
    let beside = boxes.program.with_extension("new");
    std::fs::write(&beside, "another").unwrap();
    std::fs::rename(&beside, &boxes.program).unwrap();
    assert_eq!(boxes.command(sh()), Err(WhyNoBox::ProgramReplaced));
    assert_eq!(boxes.can(), Err(WhyNoBox::ProgramReplaced));
    std::fs::remove_file(&boxes.program).unwrap();
    assert_eq!(boxes.can(), Err(WhyNoBox::ProgramReplaced));
    // And it is asked again: a restart is not the only way back.
    assert_eq!(boxes.known(), None);
    assert!(!WhyNoBox::ProgramReplaced.is_machines());
}

/// Findings A4 and N6. Fails if a box is made while a link the user can lay
/// elsewhere leads to one of Mimir's directories, planted before the first box
/// or after it, if the refusal does not name it, or if where the directories
/// are is settled on what such a link leads to.
#[test]
fn a_link_on_the_way_to_mimirs_directories_makes_no_box() {
    use std::os::unix::fs::symlink;
    let place = tempfile::tempdir().unwrap();
    let place = std::fs::canonicalize(place.path()).unwrap();
    let at = |name: &str| place.join(name);
    std::fs::create_dir_all(at("home/.local")).unwrap();
    std::fs::create_dir(at("other")).unwrap();
    std::fs::write(at("mimir"), "one").unwrap();
    let home = at("home").to_str().unwrap().to_owned();
    let boxes = Boxes::new(at("mimir"), |name| (name == "HOME").then(|| home.clone()));
    let sh = || vec!["sh".to_owned()];
    let share = at("home/.local/share");

    symlink(at("other"), &share).unwrap();
    assert_eq!(boxes.command(sh()), Err(WhyNoBox::LinkOnTheWay));
    assert_eq!(boxes.link(), Some(share.clone()));
    assert!(!WhyNoBox::LinkOnTheWay.is_machines());

    // The remedy: a real directory.
    std::fs::remove_file(&share).unwrap();
    let first = boxes.command(sh()).unwrap();
    assert_eq!(boxes.link(), None);
    assert!(first.iter().any(|word| Path::new(word) == share));
    let other = at("other");
    assert!(!first.iter().any(|word| Path::new(word).starts_with(&other)));

    // And one that is planted while Mimir runs.
    std::fs::rename(&share, at("home/aside")).unwrap();
    symlink(&other, &share).unwrap();
    assert_eq!(boxes.command(sh()), Err(WhyNoBox::LinkOnTheWay));
}

/// Finding N6. Fails if a machine that makes no box for anybody refuses the
/// pane for a link: there is nothing the link could undo.
#[test]
fn a_machine_that_makes_no_box_is_asked_before_the_links() {
    let (boxes, place) = with_a_program();
    let home = place.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::os::unix::fs::symlink(place.path(), home.join(".local")).unwrap();
    *boxes.tried.lock().unwrap() = Some(Err(WhyNoBox::Policy));
    assert_eq!(boxes.can(), Err(WhyNoBox::Policy));
    *boxes.tried.lock().unwrap() = Some(Ok(()));
    assert_eq!(boxes.can(), Err(WhyNoBox::LinkOnTheWay));
}

/// Findings N2 and N3. Fails if a box names only the programs of the Mimir
/// that opens it: the installed ones and a helper of the user's would be there
/// to replace, and run outside at their next start.
#[test]
fn every_program_that_is_started_outside_is_named_wherever_this_run_is_from() {
    let (boxes, place) = with_a_program();
    let home = place.path().join("home");
    let installed = home.join(".local/bin");
    let words = boxes.command(vec!["sh".to_owned()]).unwrap();
    for name in ["mimir", "mimir-hook"] {
        for program in [installed.join(name), boxes.program.with_file_name(name)] {
            let named = [STARTED, program.to_str().unwrap()];
            assert!(words.windows(2).any(|two| two == named), "{program:?}");
        }
    }
    let tmux = home.join("brew/bin/tmux");
    let all = started_outside(&boxes.program, None, vec![tmux.clone(), tmux.clone()]);
    assert_eq!(all.iter().filter(|one| **one == tmux).count(), 1);
}

/// Findings N2 and N3. Fails if of a program that is reached over a link only
/// the link is named, or if the way to that link is lost.
#[test]
fn a_program_behind_a_link_is_named_itself_and_the_link_beside_it() {
    let (boxes, place) = with_a_program();
    let place = std::fs::canonicalize(place.path()).unwrap();
    let (link, real) = (place.join("home/.local/bin/mimir"), place.join("opt/mimir"));
    for file in [&link, &real] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    }
    std::fs::write(&real, "two").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let settled = boxes.settled();
    assert!(settled.programs.contains(&real), "{settled:?}");
    assert!(!settled.programs.contains(&link), "{settled:?}");
    assert!(settled.links.contains(&link), "{settled:?}");
}

/// Finding N5, on a real file system. Fails if an earlier box decides by a
/// `chmod` of the home what the next one holds: judge by `access` alone again.
#[test]
fn a_home_that_is_closed_right_now_still_has_its_ways_held() {
    use std::os::unix::fs::PermissionsExt;
    let place = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(place.path()).unwrap().join("home");
    let share = home.join(".local/share");
    std::fs::create_dir_all(&share).unwrap();
    let mode = |mode: u32| {
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let bases = Bases {
        entries: vec![share.clone()],
        ..Bases::default()
    };
    mode(0o500);
    let plan = planned(&bases, &|_| None);
    mode(0o700);
    let held = plan.unwrap().hold;
    for way in [home.join(".local"), share] {
        assert!(held.contains(&way), "{way:?} in {held:?}");
    }
}

/// Finding N7. Fails if what a killed box left stays for ever, or if anything
/// else goes: the directory of a box that runs, one that is just being made,
/// another name, or what a link of such a name leads to.
#[test]
fn only_what_a_box_left_that_is_gone_is_removed() {
    use rustix::fs::{flock, FlockOperation};
    let place = tempfile::tempdir().unwrap();
    let at = |name: &str| place.path().join(name);
    let made = |name: &str| {
        std::fs::create_dir(at(name)).unwrap();
        std::fs::write(at(name).join("file"), "x").unwrap();
    };
    let (left, runs) = ("mimir-box-00000000000000aa", "mimir-box-00000000000000bb");
    let link = "mimir-box-00000000000000cc";
    let others = ["mimir-box-notes", "project"];
    for name in [left, runs].into_iter().chain(others) {
        made(name);
    }
    std::os::unix::fs::symlink(at("project"), at(link)).unwrap();
    // The outer process of a box holds this.
    let held = std::fs::File::open(at(runs)).unwrap();
    flock(&held, FlockOperation::NonBlockingLockExclusive).unwrap();

    mimir_box::remove_left_in(place.path(), YOUNG).unwrap();
    assert!(at(left).exists(), "it may be one that is just being made");
    // Not at one look: a child that another test starts just now shares every
    // lock of this process until it runs its own program (red on x86-64 on
    // 1 January 2027).
    let goes = |name: &str| {
        let began = std::time::Instant::now();
        loop {
            mimir_box::remove_left_in(place.path(), Duration::ZERO).unwrap();
            if !at(name).exists() {
                return true;
            }
            if began.elapsed() > Duration::from_secs(20) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    assert!(goes(left));
    for name in [runs].into_iter().chain(others) {
        assert!(at(name).join("file").exists(), "{name}");
    }
    assert!(at(link).is_symlink());
    // And once its process is gone, however it ended, that one goes too.
    drop(held);
    assert!(goes(runs));
}

/// Fails if a place of the core gets lost on the way, if a word of the
/// program is taken for one of the box, or if the program changes.
#[test]
fn the_command_of_a_box_is_read_as_it_was_written() {
    let program = ["/bin/x", "--try", "--", "--tmux", "a b"].map(str::to_owned);
    let boxes = with_a_program();
    let line = boxes.0.command(program.to_vec()).expect("a command");
    assert_eq!(line[0], boxes.0.program.to_str().unwrap());
    assert_eq!(line[1], WORD);
    let read = read(line[2..].iter().map(OsString::from).collect());
    let expected = Asked::Run {
        bases: boxes.0.settled().clone(),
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

/// Fails if a session with a pane that is in no box is said to be in one, or
/// if an answer nobody expects (an older tmux) counts as yes. What tmux makes
/// of the question is tested with a real one (`mimir-ui`,
/// `tests/pane_box_tmux.rs`).
#[test]
fn a_session_is_in_a_box_only_if_every_pane_of_it_is() {
    assert!(all_in_boxes("1\n"));
    assert!(all_in_boxes("1\n1\n"));
    for other in ["", "0\n", "1\n0\n", "#{m/r:x}\n", "1 \n", "\n"] {
        assert!(!all_in_boxes(other), "{other:?}");
    }
}

/// Fails if a pane without a box, or a line that does not read, counts as one
/// with a box: the word of its first process would be believed.
#[test]
fn only_panes_in_a_box_have_a_first_process_whose_word_counts() {
    assert_eq!(boxed_among("1 4711\n0 815\n1 9\n"), [4711, 9]);
    for other in [
        "", "0 7\n", "1\n", "1 \n", "1 0\n", "1 x\n", "11 7\n", "1  7\n", " 1 7\n",
    ] {
        assert!(boxed_among(other).is_empty(), "{other:?}");
    }
}

/// Fails if a reason is guessed from one sign where another says more.
#[test]
fn the_reason_is_read_from_the_step_and_the_settings_of_the_system() {
    use WhyNoBox::{NamespacesOff, NoProc, Policy, Root, Unknown};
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
    for (step, error, facts, reason) in [
        (Step::Namespaces, Errno::NOSYS, open, NamespacesOff),
        // What a program of the user can bring about is no word of the
        // machine (finding A5).
        (Step::Namespaces, Errno::NOSPC, open, Unknown),
        (Step::Hide, Errno::ACCESS, restricted, Unknown),
        (Step::Hide, Errno::PERM, open, Unknown),
        // Nor is what lies in the way of the search for sockets.
        (Step::Search, Errno::ACCESS, restricted, Unknown),
        (Step::Search, Errno::PERM, open, Unknown),
        (Step::Namespaces, Errno::PERM, off, NamespacesOff),
        (Step::Namespaces, Errno::PERM, open, Policy),
        (Step::Mounts, Errno::ACCESS, restricted, Policy),
        (Step::Numbers, Errno::PERM, restricted, Policy),
        (Step::Proc, Errno::PERM, open, NoProc),
        (Step::Mounts, Errno::ACCESS, open, Unknown),
        (Step::Terminal, Errno::NOENT, open, Unknown),
    ] {
        let line = refused(step, error);
        assert_eq!(why(&line, &facts), reason, "{line:?} {facts:?}");
    }
    for (line, reason) in [("root 0", Root), ("", Unknown), ("something else", Unknown)] {
        assert_eq!(why(line, &open), reason, "{line:?}");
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

/// Findings A5, A11 and N8. Fails if a run without a program for its boxes
/// counts as one that makes them, or if a box that was tried and failed for a
/// reason that is not the machine's is kept as an answer, or ever makes a pane
/// plain.
#[test]
fn only_a_reason_of_the_machine_is_kept() {
    let without = boxes();
    assert_eq!(without.known(), None);
    assert_eq!(without.can(), Err(WhyNoBox::NoProgram));
    assert_eq!(without.known(), None);
    assert_eq!(
        without.command(vec!["sh".to_owned()]),
        Err(WhyNoBox::NoProgram)
    );

    // A file that is no program: it cannot be started.
    let (broken, _place) = with_a_program();
    assert_eq!(broken.can(), Err(WhyNoBox::Unknown));
    assert_eq!(broken.known(), None);
    let not_the_machines: Vec<WhyNoBox> = WhyNoBox::ALL
        .into_iter()
        .filter(|why| !why.is_machines())
        .collect();
    assert_eq!(
        not_the_machines,
        [
            WhyNoBox::NoProgram,
            WhyNoBox::ProgramReplaced,
            WhyNoBox::LinkOnTheWay,
            WhyNoBox::TooSlow,
            WhyNoBox::Unknown
        ]
    );
}

/// The diagnosis ("Warum die Box ab Werk noch aus ist"). Fails if a box that
/// was tried and failed does not say at which place, if a name with blanks is
/// cut, if a line break in a name makes a second line, or if anything is kept
/// that does not begin with a step.
#[test]
fn a_box_that_failed_says_the_step_the_error_and_the_place() {
    use super::why::kept;
    let refused = Refused {
        step: Step::Hide,
        error: Errno::BUSY.into(),
        path: Some("/home/u/my project/a\nb".into()),
    };
    let line = said(&refused);
    let busy = Errno::BUSY.raw_os_error();
    assert_eq!(line, format!("hide {busy} /home/u/my project/a b"));
    assert_eq!(kept(&format!("{line}\n")), Some(line.clone()));
    // The reason is read as before, whatever follows the number.
    assert_eq!(why(&line, &Facts::default()), WhyNoBox::Unknown);
    let snapshot = Refused {
        step: Step::Snapshot,
        error: std::io::Error::other("x"),
        path: Some("/home/u/.local/share/mimir-rs".into()),
    };
    assert_eq!(said(&snapshot), "snapshot 0 /home/u/.local/share/mimir-rs");
    assert_eq!(why(&said(&snapshot), &Facts::default()), WhyNoBox::Unknown);
    for other in ["", "anything 0", "  ", "hello hide 1"] {
        assert_eq!(kept(other), None, "{other:?}");
    }
}
