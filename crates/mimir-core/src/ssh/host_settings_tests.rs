use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;

use super::*;

/// Runs [`WRITE_SETTINGS`] as the host would, below a home made for the
/// test, with `cp` as the body of a function in the place of that
/// program. Gives back the exit code.
fn write_settings_as(
    home: &Path,
    old: Option<&[u8]>,
    new: &[u8],
    cp: Option<&str>,
    backup: &str,
) -> i32 {
    // The script looks in the places of the system first; a function
    // of the shell goes before those.
    let script = match cp {
        Some(body) => format!("cp() {{ {body}; }}; {WRITE_SETTINGS}"),
        None => WRITE_SETTINGS.to_owned(),
    };
    assert!(std::fs::metadata(home).unwrap().permissions().mode() & 0o022 == 0);
    run(home, &script, old, new, backup)
}

/// Runs a script of this module that writes.
fn run(home: &Path, script: &str, old: Option<&[u8]>, new: &[u8], backup: &str) -> i32 {
    use std::io::Write;
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg("mimir")
        .args([".claude", "settings.json"])
        .arg(old.map_or_else(|| "none".to_owned(), |bytes| bytes.len().to_string()))
        .arg(new.len().to_string())
        .arg(backup)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = old.unwrap_or_default().to_vec();
    input.extend_from_slice(new);
    // A script that refuses reads nothing.
    let _ = child.stdin.take().unwrap().write_all(&input);
    child.wait().unwrap().code().unwrap()
}

fn write_settings(home: &Path, old: Option<&[u8]>, new: &[u8], cp: Option<&str>) -> i32 {
    write_settings_as(home, old, new, cp, "replace")
}

/// Finding M10 of the council: the second write put a file with
/// Mimir's entries in the place of the one from before Mimir.
#[test]
fn the_backup_from_before_mimir_stays_through_every_later_write() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let backup = home.join(".claude/settings.json.mimir-backup");
    assert_eq!(write_settings(home, None, b"before", None), 0);
    assert!(!backup.exists());
    assert_eq!(write_settings(home, Some(b"before"), b"ours", None), 0);
    assert_eq!(std::fs::read(&backup).unwrap(), b"before");
    let keep = |old: &[u8], new: &[u8]| write_settings_as(home, Some(old), new, None, "keep");
    assert_eq!(keep(b"ours", b"ours again"), 0);
    assert_eq!(std::fs::read(&backup).unwrap(), b"before");
    // Without one there is a copy of the old file at least.
    std::fs::remove_file(&backup).unwrap();
    assert_eq!(keep(b"ours again", b"after"), 0);
    assert_eq!(std::fs::read(&backup).unwrap(), b"ours again");
    assert_eq!(
        names_in_claude(home),
        ["settings.json", "settings.json.mimir-backup"]
    );
}

/// The names in `~/.claude` below this home, sorted.
fn names_in_claude(home: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(home.join(".claude"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Findings M16 and V6 of the council.
#[test]
fn the_settings_are_written_only_where_nobody_else_writes_and_leave_nothing_beside() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let claude = home.join(".claude");
    let file = claude.join("settings.json");
    let mode = |bits: u32| {
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    // Made anew, for the user alone.
    assert_eq!(write_settings(home, None, b"{\"a\":1}", None), 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"{\"a\":1}");
    let made = std::fs::metadata(&claude).unwrap().permissions().mode();
    assert_eq!(made & 0o777, 0o700);
    // Writable for everyone: refused, and nothing is written.
    for bits in [0o777, 0o1777, 0o702] {
        mode(bits);
        assert_eq!(
            write_settings(home, Some(b"{\"a\":1}"), b"{}", None),
            50,
            "{bits:o}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"{\"a\":1}");
        assert_eq!(names_in_claude(home), ["settings.json"]);
    }
    // Readable for others, as Claude Code makes it, is no reason.
    mode(0o755);
    assert_eq!(write_settings(home, Some(b"{\"a\":1}"), b"{}", None), 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"{}");
    // Nothing but the file and its backup is left.
    assert_eq!(
        names_in_claude(home),
        ["settings.json", "settings.json.mimir-backup"]
    );
}

/// Findings M16 and V6 of the council: what Claude Code writes into the
/// file while Mimir prepares the new one was overwritten.
#[test]
fn a_settings_file_that_changes_while_the_new_one_is_prepared_is_not_overwritten() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let file = home.join(".claude/settings.json");
    std::fs::create_dir(home.join(".claude")).unwrap();
    std::fs::write(&file, b"{}").unwrap();
    // `cp` runs between the two comparisons: here it is also the
    // program that writes the file meanwhile.
    let meanwhile = "command cp \"$@\"; printf changed >| \"$f\"";
    assert_eq!(
        write_settings(home, Some(b"{}"), b"{\"b\":2}", Some(meanwhile)),
        48
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"changed");
    assert_eq!(names_in_claude(home), ["settings.json"]);
}

fn mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

/// A script with other files in the place of the ones that say who is in a
/// group on the host.
fn with_accounts(place: &Path, group: &str, passwd: &str, nsswitch: &str) -> String {
    let mut script = WRITE_SETTINGS.to_owned();
    for (name, text) in [
        ("group", group),
        ("passwd", passwd),
        ("nsswitch.conf", nsswitch),
    ] {
        let file = place.join(name);
        std::fs::write(&file, text).unwrap();
        script = script.replace(&format!("/etc/{name}"), file.to_str().unwrap());
    }
    script
}

/// Finding R12 of the seventh review: the mode of the file itself was never
/// looked at, nor that of the home above. Fails without
/// `only_mine "$f"` or `only_mine . above` in the script.
#[test]
fn the_settings_are_not_written_where_others_can_change_the_file_or_the_home() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let file = home.join(".claude/settings.json");
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    for bits in [0o666, 0o602, 0o606] {
        mode(&file, bits);
        assert_eq!(
            write_settings(home, Some(b"{}"), b"{ }", None),
            50,
            "{bits:o}"
        );
    }
    mode(&file, 0o644);
    for bits in [0o777, 0o703] {
        mode(home, bits);
        let refused = run(home, WRITE_SETTINGS, Some(b"{}"), b"{ }", "replace");
        assert_eq!(refused, 50, "{bits:o}");
    }
    mode(home, 0o755);
    assert_eq!(names_in_claude(home), ["settings.json"]);
    assert_eq!(write_settings(home, Some(b"{}"), b"{ }", None), 0);
}

/// Finding R12: a group was taken for private by its name. The branch of the
/// group, with accounts made for the test. Fails where the members of the
/// group, those who start in it, or the source of the accounts are not
/// looked at.
#[test]
fn a_write_bit_of_the_group_counts_as_private_only_if_nobody_else_is_in_it() {
    use std::os::unix::fs::MetadataExt;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let accounts = tempfile::tempdir().unwrap();
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    let claude = home.join(".claude");
    mode(&claude, 0o775);
    let (user, group) = {
        let found = std::fs::metadata(&claude).unwrap();
        (found.uid(), found.gid())
    };
    let name = std::process::Command::new("id")
        .arg("-un")
        .output()
        .unwrap();
    let name = String::from_utf8(name.stdout).unwrap().trim().to_owned();
    let me = format!("{name}:x:{user}:{group}::/home/me:/bin/sh\n");
    let another = user + 1;
    let files = "passwd: files systemd\ngroup: files # nobody else\n";
    let private = format!("{name}:x:{group}:\n");
    let listed_me = format!("{name}:x:{group}:{name}\n");
    let with_another = format!("{name}:x:{group}:deploy\n");
    let with_both = format!("{name}:x:{group}:{name},deploy");
    let not_listed = format!("{name}:x:{}:\n", group + 1);
    let starts_in_it = format!("{me}deploy:x:{another}:{group}::/home/deploy:/bin/sh");
    for (group, passwd, nsswitch, expected) in [
        (&private, &me, files, 0),
        (&listed_me, &me, files, 0),
        // The name of the group is that of the user, and others are in it.
        (&with_another, &me, files, 50),
        (&with_both, &me, files, 50),
        (&private, &starts_in_it, files, 50),
        (&not_listed, &me, files, 50),
        // A directory service need not say who else is in it.
        (&private, &me, "passwd: files sss\ngroup: files sss\n", 50),
        (&private, &me, "passwd:files\ngroup:files ldap", 50),
    ] {
        let script = with_accounts(accounts.path(), group, passwd, nsswitch);
        assert_eq!(
            run(home, &script, Some(b"{}"), b"{}", "keep"),
            expected,
            "{group:?} {passwd:?} {nsswitch:?}"
        );
    }
    // Nobody asks who is in the group where it may not write.
    mode(&claude, 0o755);
    let script = with_accounts(accounts.path(), &with_another, &me, files);
    assert_eq!(run(home, &script, Some(b"{}"), b"{}", "keep"), 0);
}

/// Finding R12: an access control list shows as bits of the group. Skipped
/// where the system has no `setfacl` or the file system no lists.
#[test]
fn an_access_control_list_is_never_private() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    let claude = home.join(".claude");
    let set = std::process::Command::new("setfacl")
        .args(["-m", "u:nobody:rwx"])
        .arg(&claude)
        .stderr(Stdio::null())
        .status();
    if !set.is_ok_and(|status| status.success()) {
        eprintln!("skipped: no access control lists here");
        return;
    }
    assert_eq!(write_settings(home, Some(b"{}"), b"{ }", None), 50);
}

/// Finding R33: a `head` that reads ahead took bytes of the new file with
/// the old one. Fails where the input is taken apart as it comes: the
/// function in the place of `head` here reads all there is.
#[test]
fn the_two_files_of_the_input_are_told_apart_also_by_a_head_that_reads_ahead() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert_eq!(write_settings(home, None, b"old", None), 0);
    let greedy = "head() { command head \"$@\"; cat > /dev/null; }; ";
    let script = format!("{greedy}{WRITE_SETTINGS}");
    assert_eq!(
        run(home, &script, Some(b"old"), b"the new one", "replace"),
        0
    );
    let file = home.join(".claude/settings.json");
    assert_eq!(std::fs::read(file).unwrap(), b"the new one");
}

/// Finding R33: a script that was killed left a copy of the settings behind
/// for good. Only what is older than a day goes: a younger one may be at
/// work.
#[test]
fn what_a_killed_script_left_is_taken_away_after_a_day() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    let left = |name: &str| {
        let directory = home.join(".claude").join(name);
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("old"), "{}").unwrap();
        directory
    };
    let old = left(".settings.json.mimir-aaaaaaaaaa");
    let _young = left(".settings.json.mimir-bbbbbbbbbb");
    let days_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    std::fs::File::open(&old)
        .unwrap()
        .set_modified(days_ago)
        .unwrap();
    assert_eq!(write_settings(home, Some(b"{}"), b"{ }", None), 0);
    assert_eq!(
        names_in_claude(home),
        [
            ".settings.json.mimir-bbbbbbbbbb",
            "settings.json",
            "settings.json.mimir-backup"
        ]
    );
}

/// Finding R33: after a lost connection a second run said that nothing was
/// written although the first one wrote. Fails where the file as it is now
/// is not compared with both.
#[test]
fn a_write_nobody_heard_the_end_of_is_told_by_the_file() {
    let now = |bytes: &[u8]| HostFile::Regular(bytes.to_vec());
    let (before, after) = (Some(&b"old"[..]), Some(&b"new"[..]));
    assert_eq!(found_after(&now(b"new"), before, after), Ok(()));
    assert_eq!(
        found_after(&now(b"old"), before, after),
        Err(SettingsRefused::NotWritten)
    );
    assert_eq!(
        found_after(&now(b"else"), before, after),
        Err(SettingsRefused::NotKnown)
    );
    assert_eq!(found_after(&HostFile::Missing, before, None), Ok(()));
    assert_eq!(
        found_after(&HostFile::Missing, None, after),
        Err(SettingsRefused::NotWritten)
    );
    // Only what a script says itself is taken for its word.
    assert_eq!(refusal(48), Some(SettingsRefused::Changed));
    assert_eq!(refusal(1), Some(SettingsRefused::NotWritten));
    for unheard in [SSH_FAILED, -1, 130, 137] {
        assert_eq!(refusal(unheard), None, "{unheard}");
    }
}

/// A file others can change is told as one: Mimir does not say that its
/// hooks stand there as if nobody could take them out.
#[test]
fn a_file_others_can_change_is_read_and_said_to_be_open() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    let read = || {
        let told = std::process::Command::new("/bin/sh")
            .args(["-c", READ_SETTINGS, "mimir", ".claude", "settings.json"])
            .env("HOME", home)
            .output()
            .unwrap();
        parse_settings(&told.stdout).expect("an answer").file
    };
    assert_eq!(read(), HostFile::Regular(b"{}".to_vec()));
    mode(&home.join(".claude/settings.json"), 0o666);
    assert_eq!(read(), HostFile::Open(b"{}".to_vec()));
    mode(&home.join(".claude/settings.json"), 0o600);
    mode(&home.join(".claude"), 0o777);
    assert_eq!(read(), HostFile::Open(b"{}".to_vec()));
}

/// The login shell of the host hands a script on as one word in single
/// quotes; a csh ends such a word at a line break and reads a `!` in it.
#[test]
fn the_scripts_are_one_word_for_every_login_shell() {
    for script in [READ_SETTINGS, WRITE_SETTINGS] {
        assert!(!script.contains(['\n', '\'', '!']), "{script}");
        // The rule is in both.
        assert!(script.contains("only_mine()"), "{script}");
    }
}
