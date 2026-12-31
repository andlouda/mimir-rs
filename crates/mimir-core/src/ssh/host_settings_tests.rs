use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;

use mimir_proto::{OpenPart, OpenPlace, OpenWhy};

use super::*;
use crate::only_mine::code_of;

/// What the script that writes exits with for this place.
fn open(part: OpenPart, why: OpenWhy) -> i32 {
    code_of(OpenPlace { part, why })
}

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
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let backup = home.join(".claude/settings.json.mimir-backup");
    assert_eq!(write_settings(home, None, b"before", None), 0);
    assert!(!backup.exists());
    assert_eq!(write_settings(home, Some(b"before"), b"ours", None), 0);
    assert_eq!(std::fs::read(&backup).unwrap(), b"before");
    let keep = |old: &[u8], new: &[u8]| write_settings_as(home, Some(old), new, None, "keep");
    assert_eq!(keep(b"ours", b"ours again"), 0);
    assert_eq!(std::fs::read(&backup).unwrap(), b"before");
    // Without one, a file with Mimir's entries does not become it. Changed
    // on 25 December 2026 (finding HT-M3 of the review of that day): this
    // held "there is a copy of the old file at least", which is how a
    // removal on a host Mimir made the file on left Mimir's own file there
    // as a backup for good.
    std::fs::remove_file(&backup).unwrap();
    assert_eq!(keep(b"ours again", b"after"), 0);
    assert!(!backup.exists());
    assert_eq!(names_in_claude(home), ["settings.json"]);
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
    let home = mimir_testkit::private::tempdir();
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
            open(OpenPart::Directory, OpenWhy::Everybody),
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
    let home = mimir_testkit::private::tempdir();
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

/// The script that writes with other files in the place of the ones that
/// say who is in a group on the host.
fn with_accounts(place: &Path, group: &str, passwd: &str, nsswitch: &str) -> String {
    accounts_in(WRITE_SETTINGS, place, group, passwd, nsswitch)
}

/// The same for any script with the rule in it.
fn accounts_in(script: &str, place: &Path, group: &str, passwd: &str, nsswitch: &str) -> String {
    let mut script = script.to_owned();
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
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let file = home.join(".claude/settings.json");
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    for bits in [0o666, 0o602, 0o606] {
        mode(&file, bits);
        assert_eq!(
            write_settings(home, Some(b"{}"), b"{ }", None),
            open(OpenPart::File, OpenWhy::Everybody),
            "{bits:o}"
        );
    }
    mode(&file, 0o644);
    for bits in [0o777, 0o703] {
        mode(home, bits);
        let refused = run(home, WRITE_SETTINGS, Some(b"{}"), b"{ }", "replace");
        assert_eq!(
            refused,
            open(OpenPart::Above, OpenWhy::Everybody),
            "{bits:o}"
        );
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
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let accounts = mimir_testkit::private::tempdir();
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
    // Review of the patch, S4: said as "the group of ~/.claude, not proved".
    let unproved = open(OpenPart::Directory, OpenWhy::Group);
    for (group, passwd, nsswitch, expected) in [
        (&private, &me, files, 0),
        (&listed_me, &me, files, 0),
        // The name of the group is that of the user, and others are in it.
        (&with_another, &me, files, unproved),
        (&with_both, &me, files, unproved),
        (&private, &starts_in_it, files, unproved),
        (&not_listed, &me, files, unproved),
        // A directory service need not say who else is in it.
        (
            &private,
            &me,
            "passwd: files sss\ngroup: files sss\n",
            unproved,
        ),
        (&private, &me, "passwd:files\ngroup:files ldap", unproved),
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
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    let claude = home.join(".claude");
    let set = std::process::Command::new("setfacl")
        .args(["-m", "u:nobody:rwx"])
        .arg(&claude)
        .stderr(Stdio::null())
        .status();
    if !set.is_ok_and(|status| status.success()) {
        // Either is a skip that is counted (finding TQ-2): the program is
        // missing, or the file system of the temporary directory has no
        // lists.
        if mimir_testkit::programs::need("setfacl").is_some() {
            mimir_testkit::skip("the temporary directory has no access control lists");
        }
        return;
    }
    assert_eq!(
        write_settings(home, Some(b"{}"), b"{ }", None),
        open(OpenPart::Directory, OpenWhy::AccessList)
    );
}

/// Finding R33: a `head` that reads ahead took bytes of the new file with
/// the old one. Fails where the input is taken apart as it comes: the
/// function in the place of `head` here reads all there is.
#[test]
fn the_two_files_of_the_input_are_told_apart_also_by_a_head_that_reads_ahead() {
    let home = mimir_testkit::private::tempdir();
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
    let home = mimir_testkit::private::tempdir();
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
    let home = mimir_testkit::private::tempdir();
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
    // Review of the patch, S4: with the place and the reason.
    let said = |part| {
        let why = OpenWhy::Everybody;
        HostFile::Open(b"{}".to_vec(), OpenPlace { part, why })
    };
    mode(&home.join(".claude/settings.json"), 0o666);
    assert_eq!(read(), said(OpenPart::File));
    mode(&home.join(".claude/settings.json"), 0o600);
    mode(&home.join(".claude"), 0o777);
    assert_eq!(read(), said(OpenPart::Directory));
    mode(&home.join(".claude"), 0o755);
    mode(home, 0o707);
    assert_eq!(read(), said(OpenPart::Above));
    mode(home, 0o700);
    assert_eq!(read(), HostFile::Regular(b"{}".to_vec()));
}

/// Runs [`READ_SETTINGS`], or a script made of it, below this home.
fn read_with(home: &Path, script: &str) -> HostFile {
    let told = std::process::Command::new("/bin/sh")
        .args(["-c", script, "mimir", ".claude", "settings.json"])
        .env("HOME", home)
        .output()
        .unwrap();
    parse_settings(&told.stdout).expect("an answer").file
}

/// Review of the patch, S4: `compat` in `nsswitch.conf` counted as a
/// directory service, and every older Debian or SUSE host with a umask of
/// 002 was refused. Both scripts, with accounts made for the test.
///
/// Fails where `compat` is refused whole (`private` in the rule), or taken
/// for the files although a line of them hands over to NIS.
#[test]
fn compat_counts_as_the_files_where_no_line_starts_with_a_plus_or_a_minus() {
    use std::os::unix::fs::MetadataExt;
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let accounts = mimir_testkit::private::tempdir();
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
    let private = format!("{name}:x:{group}:\n");
    let compat = "passwd: compat\ngroup: compat\nshadow: compat\n";
    let unproved = OpenPlace {
        part: OpenPart::Directory,
        why: OpenWhy::Group,
    };
    for (group, passwd, nsswitch, proved) in [
        (private.clone(), me.clone(), compat, true),
        (format!("{private}+:::\n"), me.clone(), compat, false),
        (private.clone(), format!("{me}+::::::\n"), compat, false),
        (private.clone(), format!("{me}-guest::::::"), compat, false),
        (private.clone(), me.clone(), "group: compat nis\n", false),
        // Without `compat` such a line is only a line of a file.
        (
            format!("{private}+:::\n"),
            me.clone(),
            "group: files\n",
            true,
        ),
    ] {
        let said = format!("{group:?} {passwd:?} {nsswitch:?}");
        let script = with_accounts(accounts.path(), &group, &passwd, nsswitch);
        let expected = if proved { 0 } else { code_of(unproved) };
        assert_eq!(
            run(home, &script, Some(b"{}"), b"{}", "keep"),
            expected,
            "{said}"
        );
        let script = accounts_in(READ_SETTINGS, accounts.path(), &group, &passwd, nsswitch);
        let expected = if proved {
            HostFile::Regular(b"{}".to_vec())
        } else {
            HostFile::Open(b"{}".to_vec(), unproved)
        };
        assert_eq!(read_with(home, &script), expected, "{said}");
    }
}

/// A `ls` that says another owner of the home than there is: no test can
/// give a directory away without being root.
fn home_owned_by(owner: u32, script: &str) -> String {
    format!(
        "ls() {{ if [ \"$3\" = . ]; then echo \"drwxr-xr-x 3 {owner} {owner} 4096 Jan  1 00:00 .\"; \
         else command ls \"$@\"; fi; }}; {script}"
    )
}

/// Review of the patch, S4: the owner of the directory above was never
/// asked. A home that belongs to another user who is not root passed (0755
/// or sticky), and that user can rename `.claude` away and put another in
/// its place. Root's is as good as the user's own, as for OpenSSH.
///
/// Fails without the look at the owner in `only_mine … above`, in either
/// script.
#[test]
fn a_home_that_belongs_to_another_user_is_open_to_that_user() {
    use std::os::unix::fs::MetadataExt;
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    assert_eq!(write_settings(home, None, b"{}", None), 0);
    let me = std::fs::metadata(home).unwrap().uid();
    let another = me + 4242;
    let anothers = OpenPlace {
        part: OpenPart::Above,
        why: OpenWhy::Owner,
    };
    let write = |owner| {
        let script = home_owned_by(owner, WRITE_SETTINGS);
        run(home, &script, Some(b"{}"), b"{}", "keep")
    };
    let read = |owner| read_with(home, &home_owned_by(owner, READ_SETTINGS));
    assert_eq!(write(another), code_of(anothers));
    assert_eq!(read(another), HostFile::Open(b"{}".to_vec(), anothers));
    for owner in [me, 0] {
        assert_eq!(write(owner), 0, "{owner}");
        assert_eq!(read(owner), HostFile::Regular(b"{}".to_vec()), "{owner}");
    }
    // Sticky does not help against the owner of the directory itself.
    let sticky = |script: &str| home_owned_by(another, script).replace("drwxr-xr-x", "drwxrwxrwt");
    assert_eq!(
        run(home, &sticky(WRITE_SETTINGS), Some(b"{}"), b"{}", "keep"),
        code_of(anothers)
    );
    assert_eq!(
        read_with(home, &sticky(READ_SETTINGS)),
        HostFile::Open(b"{}".to_vec(), anothers)
    );
}

/// Review of the patch, S4: for a `~/.claude` of another user (root's, say)
/// the script that reads said `open` and the one that writes `foreign`
/// (49). No test can give a directory away, so this reads the scripts: both
/// ask for the owner of the directory before the rule, and answer alike.
#[test]
fn both_scripts_call_a_directory_of_another_user_foreign() {
    let asked = "if [ -O \"$f\" ] && [ -O \"./$1\" ]; then if only_mine \"$f\"; then";
    assert!(READ_SETTINGS.contains(asked));
    // Whatever fails of the two owners ends in the one `else` that is left.
    let tail = &READ_SETTINGS[READ_SETTINGS.find(asked).unwrap()..];
    let tail = &tail[..tail.find("n=$(wc").unwrap()];
    assert!(
        tail.ends_with("else k=open-file-$pw; fi; else k=foreign; fi; fi; "),
        "{tail}"
    );
    assert!(WRITE_SETTINGS.contains("[ -O \"$d\" ] || exit 49; only_mine \"$d\" || no 1;"));
    assert!(!READ_SETTINGS.contains("k=open;"));
    assert!(!WRITE_SETTINGS.contains("exit 50"));
    // What the write script says, read back.
    assert_eq!(refusal(49), Some(SettingsRefused::Foreign));
    for part in OpenPart::ALL {
        for why in OpenWhy::ALL {
            let place = OpenPlace { part, why };
            assert_eq!(
                refusal(code_of(place)),
                Some(SettingsRefused::OpenToOthers(place))
            );
        }
    }
    assert_eq!(refusal(50), Some(SettingsRefused::NotWritten));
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
    assert!(!WRITE_PENDING.contains(['\n', '\'', '!']));
}

/// Finding M6 of the audit of the hooks on hosts (25 December 2026): a
/// script that Mimir stopped waiting for wrote the file later on, after
/// Mimir had said "not written". Guards the deadline of [`WRITE_SETTINGS`]:
/// with the two tests of the clock behind the marker `commit` taken out of
/// the script, it writes although its time is over, and the first
/// assertion fails.
#[test]
fn a_script_past_its_deadline_writes_nothing() {
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let file = home.join(".claude/settings.json");
    std::fs::create_dir(home.join(".claude")).unwrap();
    std::fs::write(&file, b"{}").unwrap();
    // The clock of the host: at the start of the script, and half a minute
    // later at every later look.
    let late = "date() { if [ -e \"$HOME/later\" ]; then echo 1030; else : > \"$HOME/later\"; echo 1000; fi; }";
    let script = format!("{late}; {WRITE_SETTINGS}");
    assert_eq!(run(home, &script, Some(b"{}"), b"{\"b\":2}", "replace"), 52);
    assert_eq!(std::fs::read(&file).unwrap(), b"{}");
    // Nothing is left beside the file: no backup, no directory, no marker.
    assert_eq!(names_in_claude(home), ["settings.json"]);
    // In time, the same script writes.
    let in_time = format!("date() {{ echo 1000; }}; {WRITE_SETTINGS}");
    assert_eq!(run(home, &in_time, Some(b"{}"), b"{\"b\":2}", "replace"), 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"{\"b\":2}");
    // The number in the script is the one Mimir counts with.
    assert!(WRITE_SETTINGS.contains(&format!("-lt {WRITE_DEADLINE_SECONDS} ]")));
    // And nothing asks the whole system to write its buffers out.
    assert!(!WRITE_SETTINGS.contains("|| sync"));
    assert!(!WRITE_SETTINGS.contains("; sync;"));
}

/// Finding L1 of the same audit: a file made anew was renamed into place
/// with `mv -f`, over a file that appeared after the last look (Claude Code
/// making its settings), which was lost without a backup. Guards the `ln`
/// of [`WRITE_SETTINGS`]: with `mv -f -- "$t/new" "$f"` in its place the
/// script ends with 0 and the file holds what Mimir wrote.
#[test]
fn a_new_file_never_replaces_one_that_appeared_meanwhile() {
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let file = home.join(".claude/settings.json");
    // The script asks the clock right before it puts the file in its
    // place: here the clock is also the program that makes one there.
    let meanwhile = "date() { if [ -e \"$HOME/later\" ]; then printf theirs >| \"$f\"; else : > \"$HOME/later\"; fi; echo 1000; }";
    let script = format!("{meanwhile}; {WRITE_SETTINGS}");
    assert_eq!(run(home, &script, None, b"{\"a\":1}", "replace"), 48);
    assert_eq!(std::fs::read(&file).unwrap(), b"theirs");
    assert_eq!(names_in_claude(home), ["settings.json"]);
}

/// Finding M6: what Mimir says of a write whose end nobody heard. Guards
/// [`unheard`]: answered by `found_after` alone (as before), the second and
/// the sixth assertion say "not written" for a write that may still
/// happen.
#[test]
fn a_write_that_may_still_happen_is_not_called_not_written() {
    let old = HostFile::Regular(b"old".to_vec());
    let (before, after) = (Some(&b"old"[..]), Some(&b"new"[..]));
    let pending = |directories, committing| {
        Some(Pending {
            directories,
            committing,
        })
    };
    let not_written = Unheard::Said(Err(SettingsRefused::NotWritten));
    let not_known = Unheard::Said(Err(SettingsRefused::NotKnown));
    // No directory of a write is seen, and the script may still be within
    // its time: one that was started late has not made its directory yet
    // (finding HT-M5 of the review of 25 December 2026; with the arm
    // `directories == 0` back in front of the wait, this says "not
    // written").
    assert_eq!(
        unheard(&old, before, after, pending(0, 0), false),
        Unheard::LookAgain
    );
    assert_eq!(
        unheard(&old, before, after, pending(0, 0), true),
        not_written
    );
    // One is left, and the script may still be within its time.
    assert_eq!(
        unheard(&old, before, after, pending(1, 0), false),
        Unheard::LookAgain
    );
    assert_eq!(
        unheard(&old, before, after, pending(1, 1), false),
        Unheard::LookAgain
    );
    assert_eq!(
        unheard(&old, before, after, None, false),
        Unheard::LookAgain
    );
    // Its time is over. A script that has not set its marker yet looks at
    // the clock after it does and writes nothing.
    assert_eq!(
        unheard(&old, before, after, pending(1, 0), true),
        not_written
    );
    // One with the marker may be writing right now.
    assert_eq!(unheard(&old, before, after, pending(1, 1), true), not_known);
    assert_eq!(unheard(&old, before, after, None, true), not_known);
    // The file says it by itself where it is the new one, or neither.
    let new = HostFile::Regular(b"new".to_vec());
    assert_eq!(
        unheard(&new, before, after, pending(1, 1), false),
        Unheard::Said(Ok(()))
    );
    let other = HostFile::Regular(b"else".to_vec());
    assert_eq!(
        unheard(&other, before, after, pending(0, 0), true),
        not_known
    );
}

/// [`WRITE_PENDING`] as the host runs it: the directories of writes that
/// are younger than a day, and which of them have the marker.
#[test]
fn what_a_write_left_beside_the_file_is_counted() {
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let claude = home.join(".claude");
    std::fs::create_dir(&claude).unwrap();
    let asked = || {
        let told = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(WRITE_PENDING)
            .arg("mimir")
            .args([".claude", "settings.json"])
            .env("HOME", home)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        parse_pending(&told.stdout)
    };
    let none = Pending {
        directories: 0,
        committing: 0,
    };
    assert_eq!(asked(), Some(none));
    // A script that is at its last step: the marker holds its number, and
    // it runs (here: this test). One that was killed there left a marker
    // with the number of a process that is gone (finding HT-L4).
    let running = std::process::id().to_string();
    let mut ended = std::process::Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .unwrap();
    let gone = ended.id().to_string();
    ended.wait().unwrap();
    let left = |name: &str, marker: Option<&str>| {
        let directory = claude.join(name);
        std::fs::create_dir(&directory).unwrap();
        if let Some(process) = marker {
            std::fs::write(directory.join("commit"), format!("{process}\n")).unwrap();
        }
        directory
    };
    left(".settings.json.mimir-aaaaaaaaaa", Some(&running));
    left(".settings.json.mimir-bbbbbbbbbb", None);
    left(".settings.json.mimir-eeeeeeeeee", Some(&gone));
    left(".settings.json.mimir-ffffffffff", Some("1; touch pwned"));
    // One of another file, and one that is older than a day: not counted.
    left(".other.json.mimir-cccccccccc", Some(&running));
    let old = left(".settings.json.mimir-dddddddddd", Some(&running));
    let days_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    std::fs::File::open(&old)
        .unwrap()
        .set_modified(days_ago)
        .unwrap();
    assert_eq!(
        asked(),
        Some(Pending {
            directories: 4,
            committing: 1,
        })
    );
    assert!(!home.join("pwned").exists() && !claude.join("pwned").exists());
    // A host that cannot say is never "nothing pending" (finding HT-M5):
    // without `find` the answer is no answer.
    let blind = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("find() {{ return 1; }}; {WRITE_PENDING}"))
        .arg("mimir")
        .args([".claude", "settings.json"])
        .env("HOME", home)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(blind.stdout, b"pending ? ?\n");
    assert_eq!(parse_pending(&blind.stdout), None);
    // What a host says is read strictly.
    assert_eq!(
        parse_pending(b"pending 2 1\n"),
        Some(Pending {
            directories: 2,
            committing: 1,
        })
    );
    for told in [
        &b"pending 1 2\n"[..],
        b"pending 1\n",
        b"pending 1 1",
        b"pending a 0\n",
        b"pending 1 0 0\n",
        b"pending 1 0\nmore\n",
        b"",
    ] {
        assert_eq!(parse_pending(told), None);
    }
}

/// Finding HT-M3 of the review of 25 December 2026: on a host without
/// `~/.claude` a setup and a removal left Mimir's own file behind as
/// `settings.json.mimir-backup`, and the plan said nothing of Mimir's is
/// left. Guards `case $5 in keep) ;;` of [`WRITE_SETTINGS`]: with the old
/// `[ "$5" = keep ] && [ -f "$b" ]` the directory holds the backup after
/// the last step.
#[test]
fn a_file_with_mimirs_entries_never_becomes_the_backup() {
    let home = mimir_testkit::private::tempdir();
    let home = home.path();
    let made = b"{\"hooks\":{}}";
    // The setup on a host that had no file: no backup.
    assert_eq!(write_settings_as(home, None, made, None, "replace"), 0);
    assert_eq!(names_in_claude(home), ["settings.json"]);
    // A second setup over Mimir's own file: still none.
    let again = b"{\"hooks\":{\"Stop\":[]}}";
    assert_eq!(write_settings_as(home, Some(made), again, None, "keep"), 0);
    assert_eq!(names_in_claude(home), ["settings.json"]);
    // The removal (`delete`): the directory is empty.
    let code = run_delete(home, again, "keep");
    assert_eq!(code, 0);
    assert!(names_in_claude(home).is_empty());
    // A file of the user's from before Mimir is kept as ever, and stays
    // through a write under `keep`.
    assert_eq!(write_settings_as(home, None, b"{}", None, "replace"), 0);
    assert_eq!(
        write_settings_as(home, Some(b"{}"), made, None, "replace"),
        0
    );
    assert_eq!(write_settings_as(home, Some(made), again, None, "keep"), 0);
    assert_eq!(
        std::fs::read(home.join(".claude/settings.json.mimir-backup")).unwrap(),
        b"{}"
    );
}

/// Runs [`WRITE_SETTINGS`] to take the file away (`delete`).
fn run_delete(home: &Path, old: &[u8], backup: &str) -> i32 {
    use std::io::Write;
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(WRITE_SETTINGS)
        .arg("mimir")
        .args([".claude", "settings.json"])
        .arg(old.len().to_string())
        .arg("delete")
        .arg(backup)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(old);
    child.wait().unwrap().code().unwrap()
}
