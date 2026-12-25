//! The words of a simple command, and what can be a rule.

use super::*;

#[test]
fn a_simple_command_gives_its_words_without_quotes() {
    let table: &[(&str, &[&str])] = &[
        ("git status", &["git", "status"]),
        ("  git   status  -s ", &["git", "status", "-s"]),
        ("git commit -m 'a b'", &["git", "commit", "-m", "a b"]),
        ("echo \"a b\" c", &["echo", "a b", "c"]),
        ("ls -la", &["ls", "-la"]),
        ("ls *.rs", &["ls", "*.rs"]),
        (
            "cargo test -- --nocapture",
            &["cargo", "test", "--", "--nocapture"],
        ),
    ];
    for (command, expected) in table {
        let judgment = judge(command, &[]);
        assert!(judgment.may_be_ruled(), "{command}: {judgment:?}");
        let expected: Vec<String> = expected.iter().map(|word| (*word).to_owned()).collect();
        assert_eq!(judgment.words, expected, "{command}");
    }
}

#[test]
fn an_empty_command_has_no_words_and_is_not_simple() {
    for command in ["", "   ", "\t"] {
        let judgment = judge(command, &[]);
        assert!(judgment.words.is_empty());
        assert!(!judgment.may_be_ruled());
    }
}

#[test]
fn a_rule_covers_the_same_first_words_compared_as_whole_words() {
    let rule = words("git status");
    assert!(covers(&rule, &words("git status")));
    assert!(covers(&rule, &words("git status -s")));
    assert!(!covers(&rule, &words("git stash")));
    assert!(!covers(&rule, &words("git statusx")));
    assert!(!covers(&rule, &words("git")));
    assert!(!covers(&rule, &words("/usr/bin/git status")));
    assert!(!covers(&[], &words("git status")));
    assert!(covers(&words("ls"), &words("ls -la /tmp")));
}

#[test]
fn the_question_offers_the_program_and_a_plain_subcommand() {
    assert_eq!(suggested_words(&words("git status -s")), 2);
    assert_eq!(suggested_words(&words("cargo test -p x")), 2);
    assert_eq!(suggested_words(&words("ls -la")), 1);
    assert_eq!(suggested_words(&words("cat /etc/hosts")), 1);
    assert_eq!(suggested_words(&words("ls")), 1);
    assert_eq!(suggested_words(&[]), 0);
}

#[test]
fn only_plain_words_of_a_harmless_simple_command_can_be_a_rule() {
    assert!(is_rule_words(&words("git status")));
    assert!(is_rule_words(&words("ls")));
    assert!(is_rule_words(&words("cargo test")));
    for bad in [
        vec![],
        words("rm"),
        words("rm -rf"),
        words("ssh host"),
        words("sudo ls"),
        words("cat id_rsa"),
        words("ls;"),
        words("X=1 ls"),
        words("$X"),
        words("a b c d e"),
        vec!["git status".to_owned()],
        vec!["git\n".to_owned()],
        vec!["".to_owned()],
        vec!["l'".to_owned()],
        vec!["ls*".to_owned()],
    ] {
        assert!(!is_rule_words(&bad), "{bad:?}");
    }
}

#[test]
fn an_own_pattern_makes_a_command_that_begins_so_dangerous() {
    let own = vec![words("terraform destroy"), words("kubectl delete")];
    let judgment = judge("terraform destroy -auto-approve", &own);
    assert!(judgment
        .dangers
        .contains(&Danger::Own(words("terraform destroy"))));
    assert!(!judgment.may_be_ruled());
    assert!(judge("sudo kubectl delete pod x", &own)
        .dangers
        .contains(&Danger::Own(words("kubectl delete"))));
    assert!(judge("/usr/bin/terraform destroy", &own)
        .dangers
        .contains(&Danger::Own(words("terraform destroy"))));
    // What only begins alike is not covered.
    assert!(judge("terraform plan", &own).may_be_ruled());
    // An own pattern never makes anything milder.
    assert!(judge("rm x", &own).dangers.contains(&Danger::Remove));
}

#[test]
fn a_line_on_the_screen_is_judged_behind_any_prompt() {
    for line in [
        "user@host:~$ rm -rf /tmp/x",
        "root@host:~# rm -rf /tmp/x",
        "% rm x",
        "❯ rm x",
        "(venv) ~/src > rm x",
        "[user@host src]$ sudo reboot",
    ] {
        let judgment = judge_shown(line, &[]);
        assert!(judgment.is_dangerous(), "{line}");
        assert!(!judgment.may_be_ruled(), "{line}");
    }
    assert!(judge_shown("user@host:~$ cat ~/.ssh/id_rsa", &[]).refused);
    let harmless = judge_shown("user@host:~/src$ git status", &[]);
    assert!(!harmless.is_dangerous());
    assert!(!harmless.refused);
    // No rule ever covers Enter.
    assert!(!harmless.may_be_ruled());
}
