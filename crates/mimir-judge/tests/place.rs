//! Where a call runs: the home of its user as a fact, and the line that
//! carries it (findings J4 and J8 of the review of 24 December 2026;
//! `docs/SPEC.md`, "Wo ein Befehl steht"). The directory of the event and
//! the directories a command changes to are held by the shared list
//! `from_directory` (`tests/shared_forms.rs`).

use mimir_judge::call::{verdict, Call, Decision, Verdict};
use mimir_judge::command::{judge_at, Danger, Pattern, Place};
use serde_json::json;

fn bash(command: &str) -> Call {
    Call {
        tool: "Bash",
        fields: vec![("command", command.to_owned())],
    }
}

/// A Bash call from this directory, of a user with this home.
fn placed(command: &str, directory: &str, home: &str) -> Call {
    bash(command).in_directory(Some(directory)).at_homes([home])
}

/// Finding J4: a home was known by its spelling (`~`, `$HOME`,
/// `/home/<name>`, `/root`). On Fedora Silverblue (`/var/home/dev`) and
/// for a service account (`/srv/agent`) the rules that read from the
/// working directory saw nothing, and after `cd ~/.local/share` and `cd
/// m*` every call from inside Mimir's directory went through.
///
/// The production change this fails for: `verdict` judging without the
/// homes of the call (`Call::at_homes`, `Place::homes`), or a rule that
/// compares a home by its letters again instead of reading it as `~`
/// (`command::at_home`).
#[test]
fn a_home_that_no_spelling_tells_is_known_from_the_account_database() {
    for home in ["/var/home/dev", "/srv/agent", "/export/home/dev", "/opt/x"] {
        let from = |below: &str, command: &str| {
            verdict(&placed(command, &format!("{home}/{below}"), home), &[])
        };
        let asked = Verdict::ask("own_directory");
        let denied = Verdict::deny("ssh_files");
        assert_eq!(from(".config", "rg host"), asked, "{home}");
        assert_eq!(
            from(".local/share", "cat */ssh_profile/*.json"),
            asked,
            "{home}"
        );
        assert_eq!(
            from(".local/share", "cat mimir-rs/x.json"),
            denied,
            "{home}"
        );
        assert_eq!(from(".local/share/mimir-rs", "ls"), denied, "{home}");
        assert_eq!(from(".mimir-rs", "ls"), denied, "{home}");
        assert_eq!(from(".ssh", "cat config"), denied, "{home}");
        // The home written out in the command, from anywhere.
        let elsewhere = |command: &str| verdict(&placed(command, "/srv/work", home), &[]);
        assert_eq!(elsewhere(&format!("ls {home}/.config/*")), asked, "{home}");
        assert_eq!(
            elsewhere(&format!("tar -C {home}/.local/share -xf x.tar")),
            asked,
            "{home}"
        );
        assert_eq!(
            elsewhere(&format!("grep -r host --include=x {home}/.config")),
            asked,
            "{home}"
        );
        // Everyday work in that home is no question.
        for (below, command) in [
            ("project", "cargo test --workspace"),
            ("project", "ls *"),
            (".config", "ls"),
            (".config", "cat git/config"),
            ("work/share", "ls *"),
        ] {
            assert_eq!(
                from(below, command),
                Verdict::NONE,
                "{home} {below} {command}"
            );
        }
        // A file tool, by its pattern and from its directory.
        let glob = Call::from_tool_input(
            "Glob",
            &json!({"pattern": format!("{home}/.config/*/x.json")}),
        )
        .unwrap()
        .at_homes([home]);
        assert_eq!(verdict(&glob, &[]), asked, "{home}");
        let grep = Call::from_tool_input("Grep", &json!({"pattern": "host"}))
            .unwrap()
            .in_directory(Some(&format!("{home}/.local/share")))
            .at_homes([home]);
        assert_eq!(verdict(&grep, &[]), asked, "{home}");
    }
    // Without the home the same calls say nothing: nothing is made up.
    let unknown = bash("rg host").in_directory(Some("/var/home/dev/.config"));
    assert_eq!(verdict(&unknown, &[]), Verdict::NONE);
    // Another directory that begins like the home is not the home.
    let beside = placed("rg host", "/var/home/dev2/.config", "/var/home/dev");
    assert_eq!(verdict(&beside, &[]), Verdict::NONE);
    let beside = placed("ls /srv/agent2/.config/*", "/srv/work", "/srv/agent");
    assert_eq!(verdict(&beside, &[]), Verdict::NONE);
    // The root is nobody's home here: every path would begin in it.
    let root = placed("ls .config/*", "/srv/work", "/");
    assert_eq!(verdict(&root, &[]), Verdict::NONE);
}

/// The production change this fails for: a call that keeps more homes
/// than two, one that is no absolute path, or a home that is judged as a
/// field of the tool.
#[test]
fn a_call_keeps_at_most_two_homes_that_are_absolute_paths_beside_its_fields() {
    let call = bash("ls").at_homes(["relative", "/home/dev", "/a\nb", "/var/home/dev", "/third"]);
    assert_eq!(call.homes(), ["/home/dev", "/var/home/dev"]);
    assert_eq!(call.judged().collect::<Vec<_>>(), [("command", "ls")]);
    assert_eq!(call.directory(), None);
    // Twice the same is once, and a second call replaces the first.
    let call = call.at_homes(["/srv/agent", "/srv/agent"]);
    assert_eq!(call.homes(), ["/srv/agent"]);
    assert_eq!(bash("ls").homes(), Vec::<&str>::new());
}

/// Finding J8: the line a hook sends says where the call runs only in a
/// form an older core can refuse as a whole, by its version, and the same
/// call can be said without.
///
/// The production change this fails for: a line of version 1 that carries
/// `cwd` or `home` (a core of before answers `unreadable` to every call),
/// or `plain_check_line` carrying either.
#[test]
fn a_line_that_says_where_the_call_runs_is_one_of_version_two() {
    let mark = "0123456789abcdef0123456789abcdef";
    let call = placed("ls", "/var/home/dev/project", "/var/home/dev");
    assert!(call.is_placed());
    let line: serde_json::Value = serde_json::from_slice(&call.check_line(Some(mark))).unwrap();
    assert_eq!(
        line,
        json!({
            "v": 2,
            "mark": mark,
            "check": {
                "tool_name": "Bash",
                "tool_input": {"command": "ls"},
                "cwd": "/var/home/dev/project",
                "home": ["/var/home/dev"],
            },
        })
    );
    let plain: serde_json::Value =
        serde_json::from_slice(&call.plain_check_line(Some(mark))).unwrap();
    assert_eq!(
        plain,
        json!({
            "v": 1,
            "mark": mark,
            "check": {"tool_name": "Bash", "tool_input": {"command": "ls"}},
        })
    );
    assert!(!bash("ls").is_placed());
    assert_eq!(
        bash("ls").check_line(None),
        bash("ls").plain_check_line(None)
    );
    assert!(mimir_judge::call::RULES.contains(&mimir_judge::call::NEWER));
}

/// Findings J2 and J3, the parts no shared list can say: a command that is
/// judged without the directory of an event (`run_command` of the core)
/// follows its own `cd` all the same, and what a word names from there is
/// asked about, never refused.
///
/// The production change this fails for: reading a relative word only
/// from the directory of the event (`place::Bases`), or refusing for a
/// directory the command itself changed to.
#[test]
fn a_command_is_read_from_the_directories_it_changes_to_and_asked_about_there() {
    let nowhere = Place::default();
    let own = Danger::Pattern(Pattern::OwnDirectory);
    for command in [
        "cd ~/.local/share && cat */ssh_profile/*.json",
        "cd ~/.config && rg host",
        "(cd ~/.local/share; grep -r host .)",
        "cd ~ && cd .local/share && ls */x",
        "cd && cat .config/*/x.json",
        "cd /etc && cat ssh/sshd_config",
        "pushd $XDG_DATA_HOME && ls */x",
        "env --chdir=/home/dev/.config ls */x",
        "git -C ~/.local/share/x/.. grep -r host",
        "cd ~/.local/share && cat $PWD/*/x.json",
        "cd ~/.local/share && cat ~+/m*/x.json",
    ] {
        let judgment = judge_at(command, &[], &nowhere);
        assert!(!judgment.refused, "{command}");
        assert!(judgment.dangers.contains(&own), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    for command in [
        "cd src && ls *",
        "cd /srv/work && cat mimir-rs/README.md",
        "cd ~/work && rg host",
        "make -C build all",
        "cd /usr/share && ls */x",
        "echo cd && ls *",
    ] {
        let judgment = judge_at(command, &[], &nowhere);
        assert!(!judgment.refused, "{command}");
        assert!(!judgment.dangers.contains(&own), "{command}");
    }
    assert_eq!(
        verdict(&bash("cd /srv/work && ls"), &[]).decision,
        Decision::None
    );
}
