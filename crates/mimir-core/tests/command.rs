//! The judgment of a command line before a client has it run
//! (`docs/SPEC.md`, "Befehle prüfen statt Enter erlauben"). Pure text.
//!
//! The tables name what is found, and the last test names the disguises
//! that are not: the judgment is a net, not a wall.

use mimir_core::command::{
    covers, hide_private_keys, is_rule_words, judge, judge_shown, mark_private_keys,
    names_ssh_file, suggested_words, Danger, KeyMark, Pattern, KEY_HIDDEN,
};

#[path = "command/dangers.rs"]
mod dangers;
#[path = "command/own_directories.rs"]
mod own_directories;
#[path = "command/programs.rs"]
mod programs;
#[path = "command/rules.rs"]
mod rules;
#[path = "command/ssh_files.rs"]
mod ssh_files;

/// One list of the shared forms (`tests/data/ssh_file_forms.json`), which
/// the scripts of the checking hook on a host are held to as well
/// (`tests/guard_hook.rs`).
fn forms(section: &str) -> Vec<String> {
    let all: serde_json::Value =
        serde_json::from_str(include_str!("data/ssh_file_forms.json")).unwrap();
    let forms: Vec<String> = all[section]
        .as_array()
        .unwrap_or_else(|| panic!("no section {section}"))
        .iter()
        .map(|form| form.as_str().unwrap().to_owned())
        .collect();
    // The list is the truth of the tests that loop over it: an emptied
    // section would pass each of them (finding TQ-13). The smallest
    // section held six forms on 25 December 2026.
    assert!(forms.len() >= 6, "{section}: only {} forms", forms.len());
    forms
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// What a judgment comes to, in one word.
#[derive(Debug, PartialEq, Eq)]
enum Class {
    Refused,
    Dangerous,
    Compound,
    Simple,
}

fn class(command: &str) -> Class {
    let judgment = judge(command, &[]);
    if judgment.refused {
        Class::Refused
    } else if judgment.is_dangerous() {
        Class::Dangerous
    } else if judgment.compound {
        Class::Compound
    } else {
        Class::Simple
    }
}

#[test]
fn a_private_key_block_is_hidden_and_the_rest_stays() {
    let text = "before\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAA\nAAAA\n-----END OPENSSH PRIVATE KEY-----\nafter\n";
    let (shown, hidden) = hide_private_keys(text);
    assert!(hidden);
    assert_eq!(shown, format!("before\n{KEY_HIDDEN}\nafter\n"));
    assert!(!shown.contains("b3BlbnNzaC1rZXktdjE"));

    for begin in [
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN EC PRIVATE KEY-----",
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN ENCRYPTED PRIVATE KEY-----",
        "-----BEGIN DSA PRIVATE KEY-----",
        "-----BEGIN PGP PRIVATE KEY BLOCK-----",
        "$ cat key\n-----BEGIN OPENSSH PRIVATE KEY-----",
    ] {
        let end = begin.lines().last().unwrap().replace("BEGIN", "END");
        let text = format!("{begin}\nSECRETBODY\n{end}\n$ ");
        let (shown, hidden) = hide_private_keys(&text);
        assert!(hidden, "{begin}");
        assert!(!shown.contains("SECRETBODY"), "{begin}");
        assert!(shown.ends_with("$ "), "{begin}");
    }
}

#[test]
fn a_key_cut_off_at_either_end_is_hidden_to_that_end() {
    // The end is not on the screen yet.
    let (shown, hidden) =
        hide_private_keys("$ cat k\n-----BEGIN OPENSSH PRIVATE KEY-----\nSECRETBODY\nMORE");
    assert!(hidden);
    assert!(!shown.contains("SECRETBODY") && !shown.contains("MORE"));
    assert!(shown.starts_with("$ cat k\n"));
    // The beginning has scrolled away.
    let (shown, hidden) =
        hide_private_keys("SECRETBODY\n-----END OPENSSH PRIVATE KEY-----\n$ ls\n");
    assert!(hidden);
    assert!(!shown.contains("SECRETBODY"));
    assert!(shown.ends_with("$ ls\n"));
    // A PuTTY key file.
    let (shown, hidden) = hide_private_keys(
        "PuTTY-User-Key-File-3: ssh-ed25519\nPrivate-Lines: 1\nSECRETBODY\nPrivate-MAC: ab\nnext\n",
    );
    assert!(hidden);
    assert!(!shown.contains("SECRETBODY"));
    assert!(shown.ends_with("next\n"));
}

/// A fake key body: obviously no key at all.
const FAKE_BODY: &str = "AAAAFAKEFAKEFAKEAAAA";

#[test]
fn a_slice_that_starts_or_ends_inside_a_key_shows_none_of_its_body() {
    let begin = "-----BEGIN OPENSSH PRIVATE KEY-----";
    let end = "-----END OPENSSH PRIVATE KEY-----";
    let body = format!("{FAKE_BODY}1\n{FAKE_BODY}2\n{FAKE_BODY}3\n");
    for text in [
        // Starts inside: the end line is the first thing seen of the key.
        format!("{FAKE_BODY}2\n{FAKE_BODY}3\n{end}\n$ ls\n"),
        // Starts inside, and a whole second key follows.
        format!("{FAKE_BODY}3\n{end}\nmid\n{begin}\n{body}{end}\n$ "),
        // Ends inside: the beginning without its end.
        format!("$ cat k\n{begin}\n{FAKE_BODY}1"),
        format!("$ cat k\n{begin}\n{body}"),
        // Starts and ends inside different keys.
        format!("{FAKE_BODY}3\n{end}\nmid\n{begin}\n{FAKE_BODY}1\n"),
    ] {
        let (shown, hidden) = hide_private_keys(&text);
        assert!(hidden, "{text}");
        assert!(!shown.contains(FAKE_BODY), "{text} -> {shown}");
        assert!(shown.contains(KEY_HIDDEN), "{text}");
    }
}

#[test]
fn an_end_line_without_its_beginning_hides_everything_up_to_the_last_such_line() {
    let end = "-----END OPENSSH PRIVATE KEY-----";
    // Two end lines without a beginning: what stands between them may be
    // the body of a key as well.
    let text = format!("{FAKE_BODY}1\n{end}\n{FAKE_BODY}2\n{end}\nafter\n");
    let (shown, hidden) = hide_private_keys(&text);
    assert!(hidden);
    assert_eq!(shown, format!("{KEY_HIDDEN}\nafter\n"));
}

#[test]
fn the_marks_of_key_lines_say_where_each_block_begins() {
    let lines = [
        "before",
        "-----BEGIN RSA PRIVATE KEY-----",
        FAKE_BODY,
        "-----END RSA PRIVATE KEY-----",
        "-----BEGIN EC PRIVATE KEY-----",
        FAKE_BODY,
        "-----END EC PRIVATE KEY-----",
        "after",
    ];
    use KeyMark::{First, Inside, Shown};
    assert_eq!(
        mark_private_keys(&lines),
        [Shown, First, Inside, Inside, First, Inside, Inside, Shown]
    );
    // A text that starts inside a key: the first line opens the hidden part.
    assert_eq!(
        mark_private_keys(&[FAKE_BODY, "-----END RSA PRIVATE KEY-----", "after"]),
        [First, Inside, Shown]
    );
    assert_eq!(mark_private_keys::<&str>(&[]), Vec::<KeyMark>::new());
}

/// Finding G14: `sed 1d`, `tail` or a file kept without its begin line show
/// a key by its body alone.
#[test]
fn a_key_without_its_begin_line_is_known_by_its_body() {
    let body = format!("b3BlbnNzaC1rZXktdjEAAAAA{FAKE_BODY}");
    for text in [
        format!("$ sed 1d k | head -3\n{body}\n{FAKE_BODY}+/2\n{FAKE_BODY}==\n$ ls\n"),
        format!("$ sed 1d k | head -3\n  \"{body}\n{FAKE_BODY}\n$ ls\n"),
        format!("$ sed 1d k | head -3\n{body}\n$ ls\n"),
    ] {
        let (shown, hidden) = hide_private_keys(&text);
        assert!(hidden, "{text}");
        assert_eq!(
            shown,
            format!("$ sed 1d k | head -3\n{KEY_HIDDEN}\n$ ls\n"),
            "{text}"
        );
    }
    // A key of age is one line, wherever in the line it stands.
    let age = format!("# public key: age1xyz\nAGE-SECRET-KEY-1{FAKE_BODY}\nafter\n");
    let (shown, hidden) = hide_private_keys(&age);
    assert!(hidden);
    assert_eq!(
        shown,
        format!("# public key: age1xyz\n{KEY_HIDDEN}\nafter\n")
    );
    let (shown, _) = hide_private_keys(&format!("key=AGE-SECRET-KEY-1{FAKE_BODY}"));
    assert_eq!(shown, KEY_HIDDEN);

    // Two keys one after the other are two hints, and a whole block is one
    // as before.
    use KeyMark::{First, Inside, Shown};
    assert_eq!(
        mark_private_keys(&[body.as_str(), FAKE_BODY, body.as_str(), "a b"]),
        [First, Inside, First, Shown]
    );
    // Written in two parts, so that no scan of this repository takes the
    // made-up lines for a key.
    let edge = |word: &str| format!("-----{word} OPENSSH PRIVATE KEY-----");
    assert_eq!(
        mark_private_keys(&[
            edge("BEGIN").as_str(),
            body.as_str(),
            FAKE_BODY,
            edge("END").as_str(),
            FAKE_BODY,
        ]),
        [First, Inside, Inside, Inside, Shown]
    );
}

#[test]
fn text_without_a_private_key_is_left_as_it_is() {
    for text in [
        "",
        "hello\n",
        "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n",
        "-----BEGIN PUBLIC KEY-----\nMIIB\n-----END PUBLIC KEY-----",
        "ssh-ed25519 AAAAC3Nz user@host",
    ] {
        assert_eq!(hide_private_keys(text), (text.to_owned(), false), "{text}");
    }
}
