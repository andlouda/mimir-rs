use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;

use super::*;

fn accounts(group: &str, passwd: &str, nsswitch: Option<&str>) -> Accounts {
    Accounts {
        nsswitch: nsswitch.map(str::to_owned),
        group: group.to_owned(),
        passwd: passwd.to_owned(),
    }
}

const ME: &str = "me:x:1000:1000::/home/me:/bin/sh\n";

/// Finding R12 of the seventh review: a group with the name of the user was
/// taken for the user's own. Fails where the list, those who start in the
/// group or the source of the accounts are not looked at.
#[test]
fn a_group_is_private_only_if_it_provably_has_nobody_else() {
    let files = Some("passwd: files systemd\ngroup: files [NOTFOUND=return] # sss\n");
    let private = |group: &str, passwd: &str, nsswitch| {
        accounts(group, passwd, nsswitch).private_group(1000, 1000)
    };
    assert!(private("me:x:1000:\n", ME, files));
    assert!(private("other:x:1000:me\n", ME, None));
    assert!(!private("me:x:1000:deploy\n", ME, files));
    assert!(!private("me:x:1000:me,deploy", ME, files));
    let starts_in_it = format!("{ME}deploy:x:1001:1000::/home/deploy:/bin/sh");
    assert!(!private("me:x:1000:\n", &starts_in_it, files));
    // Not listed: not known.
    assert!(!private("me:x:1001:\n", ME, files));
    // The same group twice: every list counts.
    assert!(!private("me:x:1000:\nit:x:1000:deploy\n", ME, files));
    for elsewhere in ["passwd: files sss\n", "group:nis", "initgroups: ldap"] {
        assert!(!private("me:x:1000:\n", ME, Some(elsewhere)), "{elsewhere}");
    }
}

#[test]
fn what_others_may_write_is_told_by_the_mode_and_the_group() {
    let nobody_else = |_: u32| true;
    let others = |_: u32| false;
    let open_to_others =
        |mode, above, private: fn(u32) -> bool| others_write(mode, 1, above, private).is_some();
    assert!(!open_to_others(0o755, false, others));
    assert!(!open_to_others(0o775, false, nobody_else));
    assert!(open_to_others(0o775, false, others));
    assert!(open_to_others(0o757, false, nobody_else));
    // Sticky helps only above: in the directory itself others still make
    // files under names that are free.
    assert!(open_to_others(0o1777, false, nobody_else));
    assert!(!open_to_others(0o1777, true, others));
    assert!(open_to_others(0o777, true, nobody_else));
    // Which of the two it is: the user is told what to take away.
    assert_eq!(others_write(0o775, 1, false, others), Some(OpenWhy::Group));
    assert_eq!(
        others_write(0o777, 1, false, others),
        Some(OpenWhy::Everybody)
    );
    assert_eq!(
        others_write(0o757, 1, false, nobody_else),
        Some(OpenWhy::Everybody)
    );
}

/// Fails where only the file, or only its directory, is looked at.
#[test]
fn the_file_its_directory_and_the_one_above_all_count() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("d");
    let file = directory.join("settings.json");
    let mode = |path: &Path, bits| fs::set_permissions(path, Permissions::from_mode(bits)).unwrap();
    // Nothing there yet: Mimir makes it for the user alone.
    assert_eq!(only_mine(&file).unwrap(), Ok(()));
    fs::create_dir(&directory).unwrap();
    fs::write(&file, "{}").unwrap();
    mode(&directory, 0o755);
    mode(&file, 0o644);
    assert_eq!(only_mine(&file).unwrap(), Ok(()));
    for (path, part, open, closed) in [
        (file.as_path(), OpenPart::File, 0o646, 0o644),
        (directory.as_path(), OpenPart::Directory, 0o757, 0o755),
        (place.path(), OpenPart::Above, 0o707, 0o700),
    ] {
        mode(path, open);
        // Review of the patch, S4: said with the place and the reason.
        let refused = Err(Refused::OpenToOthers(OpenPlace {
            part,
            why: OpenWhy::Everybody,
        }));
        assert_eq!(only_mine(&file).unwrap(), refused, "{}", path.display());
        mode(path, closed);
    }
    assert_eq!(only_mine(&file).unwrap(), Ok(()));
}

/// Review of the patch, S4: `compat` counted as a directory service, and
/// every older Debian or SUSE host was refused. Without a line that hands
/// over (`+` or `-`), `compat` reads the two files and nothing else.
///
/// Fails where `compat` is refused whole, or taken for the files although a
/// line hands over to NIS.
#[test]
fn compat_counts_as_the_files_only_where_no_line_hands_over() {
    let compat = Some("passwd: compat\ngroup: compat\nshadow: compat\n");
    let private = |group: &str, passwd: &str, nsswitch| {
        accounts(group, passwd, nsswitch).private_group(1000, 1000)
    };
    assert!(private("me:x:1000:\n", ME, compat));
    // The rest of the rule still holds.
    assert!(!private("me:x:1000:deploy\n", ME, compat));
    for (group, passwd) in [
        ("me:x:1000:\n+:::\n", ME.to_owned()),
        ("me:x:1000:\n", format!("{ME}+::::::\n")),
        ("me:x:1000:\n", format!("{ME}+@admins::::::\n")),
        ("me:x:1000:\n-nobody:::\n", ME.to_owned()),
    ] {
        assert!(!private(group, &passwd, compat), "{group:?} {passwd:?}");
        // The same files without `compat`: such a line is only a line.
        let files = Some("passwd: files\ngroup: files\n");
        assert!(private(group, &passwd, files), "{group:?} {passwd:?}");
    }
    // `compat` beside a directory service is one.
    assert!(!private("me:x:1000:\n", ME, Some("group: compat sss\n")));
}

/// Review of the patch, S4: the owner of the directory above was never
/// asked. A home that belongs to another user who is not root passed, and
/// that user can rename `.claude` away and put another in its place.
///
/// Fails where anybody but the user and root counts as a safe owner.
#[test]
fn the_directory_above_has_to_be_the_users_or_roots() {
    assert!(!owner_exchanges(1000, 1000));
    assert!(!owner_exchanges(0, 1000));
    assert!(owner_exchanges(1001, 1000));
    assert!(owner_exchanges(1000, 0));
    // The real thing, as far as a test without root can make it: the
    // directory above a file in the temporary directory of the system is
    // root's and sticky, or the user's own.
    let place = tempfile::tempdir().unwrap();
    assert_eq!(
        only_mine(&place.path().join("settings.json")).unwrap(),
        Ok(())
    );
}

/// Review of the patch, S4: for a `~/.claude` that is a link into a tree of
/// dotfiles, the directory above was the one the link stands in, never the
/// one above the real directory; and the access list was asked of the link.
///
/// Fails where `only_mine` looks at the names alone (`places`).
#[test]
fn a_linked_directory_is_checked_where_it_really_is_and_where_its_link_stands() {
    let place = tempfile::tempdir().unwrap();
    let mode = |path: &Path, bits| fs::set_permissions(path, Permissions::from_mode(bits)).unwrap();
    // The names as they really are: the temporary directory may be reached
    // through a link itself.
    let root = fs::canonicalize(place.path()).unwrap();
    let home = root.join("home");
    let dotfiles = root.join("dotfiles");
    let real = dotfiles.join("claude");
    fs::create_dir(&home).unwrap();
    fs::create_dir_all(&real).unwrap();
    for directory in [&home, &dotfiles, &real] {
        mode(directory, 0o755);
    }
    std::os::unix::fs::symlink(&real, home.join(".claude")).unwrap();
    let file = home.join(".claude/settings.json");
    assert_eq!(only_mine(&file).unwrap(), Ok(()));
    fs::write(&file, "{}").unwrap();
    mode(&real.join("settings.json"), 0o644);
    assert_eq!(only_mine(&file).unwrap(), Ok(()));

    let open = |part| {
        Err(Refused::OpenToOthers(OpenPlace {
            part,
            why: OpenWhy::Everybody,
        }))
    };
    // The directory above the real one: whoever writes there exchanges it.
    mode(&dotfiles, 0o757);
    assert_eq!(only_mine(&file).unwrap(), open(OpenPart::Above));
    mode(&dotfiles, 0o755);
    // The real directory.
    mode(&real, 0o757);
    assert_eq!(only_mine(&file).unwrap(), open(OpenPart::Directory));
    mode(&real, 0o755);
    // Where the link stands: whoever writes there puts another link.
    mode(&home, 0o757);
    assert_eq!(only_mine(&file).unwrap(), open(OpenPart::Above));
    mode(&home, 0o755);
    assert_eq!(only_mine(&file).unwrap(), Ok(()));

    assert_eq!(
        places(&file).unwrap(),
        [
            (real.join("settings.json"), OpenPart::File),
            (real.clone(), OpenPart::Directory),
            (dotfiles.clone(), OpenPart::Above),
            (home.join(".claude"), OpenPart::Directory),
            (home.clone(), OpenPart::Above),
        ]
    );
}

/// What a host says of an open place is read whole or not at all.
#[test]
fn every_place_has_one_code_and_one_word_and_nothing_else_reads_as_one() {
    let mut codes = Vec::new();
    for part in OpenPart::ALL {
        for why in OpenWhy::ALL {
            let place = OpenPlace { part, why };
            let code = code_of(place);
            assert_eq!(place_of_code(code), Some(place));
            let kind = format!("open-{}-{}", part.word(), why.word());
            assert_eq!(place_of_kind(&kind), Some(place), "{kind}");
            assert!(!codes.contains(&code));
            codes.push(code);
        }
    }
    assert_eq!(codes.first(), Some(&FIRST_OPEN_CODE));
    assert_eq!(codes.last(), Some(&74));
    for code in [-1, 0, 50, 59, 75, 255, i32::MIN, i32::MAX] {
        assert_eq!(place_of_code(code), None, "{code}");
    }
    for kind in [
        "open",
        "open-",
        "open-file",
        "open-file-",
        "open-file-group-x",
        "open-home-group",
        "file",
        "OPEN-file-group",
    ] {
        assert_eq!(place_of_kind(kind), None, "{kind}");
    }
}
