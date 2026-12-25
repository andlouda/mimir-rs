//! SSH files, named by a wildcard or by braces as well.

use super::*;

#[test]
fn written_text_that_names_ssh_files_is_found() {
    assert!(names_ssh_file("cat ~/.ssh/id_rsa"));
    assert!(names_ssh_file("please read .ssh/config"));
    assert!(names_ssh_file("ssh-add"));
    assert!(!names_ssh_file("ssh host"));
    assert!(!names_ssh_file("git status"));
    assert!(!names_ssh_file("hello world"));
}

/// A glob, a class of characters or braces in the place of the name of an
/// SSH directory or of a key is refused like the name itself: the shell
/// would write the name out.
#[test]
fn ssh_files_named_by_a_glob_or_by_braces_are_refused() {
    for command in &forms("globs") {
        assert!(judge(command, &[]).refused, "{command}");
        assert!(names_ssh_file(command), "{command}");
    }
}

/// A glob that cannot stand for an SSH file is left alone.
#[test]
fn a_glob_that_names_no_ssh_file_is_not_refused() {
    for command in &forms("not_globs") {
        assert!(!judge(command, &[]).refused, "{command}");
    }
}

/// Decision of the owner of 23 December 2026: a wildcard behind a dot that
/// can stand for `.ssh` without naming it is asked about every time, by a
/// rule of its own: never refused, never let through, by no rule and no
/// switch.
#[test]
fn a_wildcard_behind_a_dot_that_can_stand_for_ssh_is_asked_about_every_time() {
    let wanted = Danger::Pattern(Pattern::HiddenGlob);
    for command in &forms("asked") {
        let judgment = judge(command, &[]);
        assert!(!judgment.refused, "{command}");
        assert!(!names_ssh_file(command), "{command}");
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
        assert!(!judgment.only_remote(), "{command}");
    }
    // Also behind `ssh`, where the developer mode lets a plain one through,
    // and on a line of the screen before Enter.
    let remote = judge("ssh host ls .???", &[]);
    assert!(remote.dangers.contains(&wanted) && !remote.only_remote());
    assert!(judge_shown("dev@host:~$ cat ~/.*/config", &[])
        .dangers
        .contains(&wanted));
    // What names the directory is refused, what cannot stand for it is no
    // question.
    for section in ["globs", "not_globs", "not_own"] {
        for command in &forms(section) {
            let judgment = judge(command, &[]);
            assert!(
                judgment.refused || !judgment.dangers.contains(&wanted),
                "{command}"
            );
        }
    }
    assert_eq!(Pattern::HiddenGlob.word(), "hidden_glob");
    assert!(Pattern::ALL.contains(&Pattern::HiddenGlob));
    assert!(mimir_core::guard::RULES.contains(&"hidden_glob"));
}

/// Finding Q2 of the sixth review: with more than 64 words from braces the
/// word was read as it stood, and `~/{…}{a,.ssh}/{…}{a,id_ed25519}` was
/// neither refused nor asked about. What stands whole between the braces is
/// refused (the forms of the list), and everything else asks, because it
/// was not looked at.
#[test]
fn braces_with_more_words_than_are_looked_at_are_never_nothing() {
    let wanted = Danger::Pattern(Pattern::ManyBraces);
    let many = "{a,b}".repeat(7);
    for command in [
        format!("cat ~/.s{many}{{sh,x}}/config"),
        format!("echo {many}"),
        format!("bash -c 'echo {many}'"),
        format!("cp x {{{}}}", vec!["y"; 65].join(",")),
    ] {
        let judgment = judge(&command, &[]);
        assert!(!judgment.refused, "{command}");
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    // Up to 64 are written out and looked at.
    let some = "{a,b}".repeat(6);
    assert!(judge(&format!("echo {some}"), &[]).dangers.is_empty());
    // The hook asks for the file tools as well.
    assert_eq!(
        mimir_core::command::path_question(&format!("/home/dev/{many}")),
        Some(Pattern::ManyBraces)
    );
    assert!(Pattern::ALL.contains(&Pattern::ManyBraces));
    assert!(mimir_core::guard::RULES.contains(&Pattern::ManyBraces.word()));
}

/// Finding P6 of the fifth review: every reading of a pattern takes one
/// pass, so that a word made of openings costs its length, not a power of
/// it, and hides nothing that stands beside it.
#[test]
fn a_word_of_nothing_but_openings_is_judged_quickly_and_hides_nothing() {
    for beside in [
        "[:".repeat(8000),
        "[".repeat(16000),
        "[[:a:]".repeat(2600),
        "[[=a:]".repeat(2600),
        "*a".repeat(8000),
        "?*".repeat(8000),
        "{".repeat(16000),
        "{,".repeat(8000),
    ] {
        let started = std::time::Instant::now();
        let start: String = beside.chars().take(8).collect();
        assert!(
            judge(&format!("cat {beside} ~/.[s][s][h]/x"), &[]).refused,
            "{start}"
        );
        // Far above what one pass takes in a debug build on a busy Pi, far
        // below what a pass for every opening would.
        assert!(started.elapsed().as_secs() < 20, "{start}");
    }
}
