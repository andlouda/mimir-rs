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
    for elsewhere in ["passwd: files sss\n", "group:compat", "initgroups: ldap"] {
        assert!(!private("me:x:1000:\n", ME, Some(elsewhere)), "{elsewhere}");
    }
}

#[test]
fn what_others_may_write_is_told_by_the_mode_and_the_group() {
    let nobody_else = |_| true;
    let others = |_| false;
    assert!(!open_to_others(0o755, 1, false, others));
    assert!(!open_to_others(0o775, 1, false, nobody_else));
    assert!(open_to_others(0o775, 1, false, others));
    assert!(open_to_others(0o757, 1, false, nobody_else));
    // Sticky helps only above: in the directory itself others still make
    // files under names that are free.
    assert!(open_to_others(0o1777, 1, false, nobody_else));
    assert!(!open_to_others(0o1777, 1, true, others));
    assert!(open_to_others(0o777, 1, true, nobody_else));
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
    for (path, open, closed) in [
        (file.as_path(), 0o646, 0o644),
        (directory.as_path(), 0o757, 0o755),
        (place.path(), 0o707, 0o700),
    ] {
        mode(path, open);
        let refused = Err(Refused::OpenToOthers);
        assert_eq!(only_mine(&file).unwrap(), refused, "{}", path.display());
        mode(path, closed);
    }
    assert_eq!(only_mine(&file).unwrap(), Ok(()));
}
