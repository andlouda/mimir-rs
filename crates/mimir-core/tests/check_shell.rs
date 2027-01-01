//! The shell around every checking hook (`mimir_core::guard::CHECK_SHELL`)
//! against what an agent can put into its environment (finding R19 of the
//! seventh review; `docs/SPEC.md`, "Hooks prüfen (PreToolUse)", "Wenn der
//! Prüfer scheitert").
//!
//! The class: a word of the shell that a function from the environment can
//! stand in for. bash hands functions on in variables (`BASH_FUNC_x%%`);
//! where `/bin/sh` is bash, a function called like a word of the wrapper
//! runs in its place, and one that ends with 0 without a word silences the
//! hook. The wrapper before took such functions away by name (`unset -f
//! printf [`), which holds only where the shell takes `[` for a name it can
//! unset. Now it has no such word at all.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use mimir_core::guard::{former_check_prefixes, BRACKET_CHECK_SHELL, CHECK_SHELL};

/// The words a shell reads without looking among its functions: reserved
/// words and special builtins (POSIX, "Special Built-In Utilities"), and
/// `printf`, which the wrapper takes away as a function first.
const KNOWN_WORDS: [&str; 14] = [
    "set", "unset", "exit", ":", "if", "then", "else", "fi", "case", "in", "esac", "{", "}",
    "printf",
];

/// The text without what stands in double quotes (`Q` in its place) and
/// without `${…}` (`V`), cut into its bare words.
fn bare_words(shell: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut quoted = false;
    let mut characters = shell.chars();
    while let Some(character) = characters.next() {
        if quoted {
            match character {
                '\\' => {
                    characters.next();
                }
                '"' => {
                    quoted = false;
                    plain.push('Q');
                }
                _ => {}
            }
        } else if character == '"' {
            quoted = true;
        } else {
            plain.push(character);
        }
    }
    let mut bare = String::new();
    let mut rest = plain.as_str();
    while let Some(at) = rest.find("${") {
        bare.push_str(&rest[..at]);
        bare.push('V');
        rest = rest[at..].split_once('}').map_or("", |(_, behind)| behind);
    }
    bare.push_str(rest);
    bare.split(|character: char| {
        character.is_whitespace() || matches!(character, ';' | '(' | ')' | '$')
    })
    .filter(|word| !word.is_empty())
    .map(str::to_owned)
    .collect()
}

/// Whether a bare word is one no function can stand in for: a known word,
/// an option, a number, an assignment, a redirection, a pattern or a
/// placeholder, or a name that `unset` is given.
fn is_harmless(word: &str) -> bool {
    KNOWN_WORDS.contains(&word)
        || word.starts_with(['-', '+', '<'])
        || word.contains(['=', '>'])
        || word.bytes().all(|byte| byte.is_ascii_digit())
        || word.chars().all(|c| matches!(c, 'Q' | 'V' | '*' | '?'))
        || word.starts_with("LD_")
}

/// The production change this fails for: any word in `CHECK_SHELL` that is
/// looked up as a command and is none of the known ones (`[`, `test`,
/// `echo`, `command`, `true`), or a `printf` before its `unset -f`.
#[test]
fn every_bare_word_of_the_shell_is_one_no_function_can_stand_in_for() {
    let words = bare_words(CHECK_SHELL);
    assert!(words.len() > 40, "{words:?}");
    for word in &words {
        assert!(is_harmless(word), "{word} in {words:?}");
    }
    for word in ["[", "]", "test", "echo", "command", "true", "false", "type"] {
        assert!(!words.iter().any(|known| known == word), "{word}");
    }
    assert!(!CHECK_SHELL.contains('['));
    // `printf` only behind the word that takes a function of its name away.
    let taken = CHECK_SHELL
        .find("unset -f printf;")
        .expect("unset -f printf");
    let used = CHECK_SHELL
        .match_indices("printf")
        .map(|(at, _)| at)
        .find(|at| *at > taken + "unset -f printf;".len())
        .expect("printf is used");
    assert!(taken < used);
    assert_eq!(
        CHECK_SHELL.find("printf"),
        Some(taken + "unset -f ".len()),
        "no printf before its unset"
    );
    // The reading itself sees the words of the shell of before.
    let before = bare_words(BRACKET_CHECK_SHELL);
    assert!(before.iter().any(|word| word == "["));
    assert!(!before.iter().all(|word| is_harmless(word)));
    // One word in single quotes for any shell.
    assert!(!CHECK_SHELL.contains('\''));
    assert!(!CHECK_SHELL.contains('!'));
}

/// The shell of before is still known as Mimir's, the newest first.
#[test]
fn the_shell_of_before_is_a_former_one() {
    let [bracket, ..] = former_check_prefixes("mimir-check");
    assert!(bracket.contains("unset -f printf [ 2>/dev/null;"));
    assert_ne!(
        bracket,
        mimir_core::guard::check_prefix("mimir-check"),
        "a former shell is never today's"
    );
}

/// Runs the wrapper with this shell as `sh`, these variables in its
/// environment and a stand-in for the checker, and gives what it printed.
fn wrapped(shell: &Path, variables: &[(&str, &str)], checker: &[&str]) -> (Option<i32>, String) {
    wrapped_in(CHECK_SHELL, shell, variables, checker)
}

/// The same with this text as the wrapper.
fn wrapped_in(
    wrapper: &str,
    shell: &Path,
    variables: &[(&str, &str)],
    checker: &[&str],
) -> (Option<i32>, String) {
    let mut command = Command::new(shell);
    command
        .arg("-c")
        .arg(wrapper)
        .arg("mimir-check")
        .args(checker)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (name, value) in variables {
        command.env(name, value);
    }
    let mut child = command.spawn().expect("the shell starts");
    let _ = child.stdin.take().expect("stdin").write_all(b"{}");
    let output = child.wait_with_output().expect("the shell ends");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// The production change this fails for: a word of the wrapper that bash
/// looks up among the functions of its environment, in the shell that is
/// called `sh` (bash in POSIX mode, as on Fedora and Arch) and in dash.
/// Each function ends the shell with 0 and no output, which Claude Code
/// reads as "go on".
#[test]
fn no_function_and_no_option_from_the_environment_silences_the_shell() {
    let place = tempfile::tempdir().unwrap();
    let mut shells = vec![Path::new("/bin/sh").to_path_buf()];
    if Path::new("/bin/bash").exists() {
        let as_sh = place.path().join("sh");
        std::os::unix::fs::symlink("/bin/bash", &as_sh).unwrap();
        shells.push(as_sh);
    }
    let denial = "{\"hookSpecificOutput\":{\"permissionDecision\":\"deny\"}}";
    let says_deny = place.path().join("deny");
    std::fs::write(&says_deny, format!("printf '%s\\n' '{denial}'\n")).unwrap();
    let says_deny = says_deny.to_str().unwrap();
    let silent = "() { exit 0; }";
    let names = [
        "printf", "[", "test", "echo", "command", "unset", "set", "exit", ":", "true", "env",
        "timeout",
    ];
    let functions: Vec<(String, &str)> = names
        .iter()
        .map(|name| (format!("BASH_FUNC_{name}%%"), silent))
        .collect();
    let mut environments: Vec<Vec<(&str, &str)>> = functions
        .iter()
        .map(|(name, body)| vec![(name.as_str(), *body)])
        .collect();
    environments.push(
        functions
            .iter()
            .map(|(name, body)| (name.as_str(), *body))
            .collect(),
    );
    // Options bash takes from its environment before its first word.
    for options in ["errexit", "nounset", "noglob", "errexit:nounset:noglob"] {
        environments.push(vec![("SHELLOPTS", options)]);
    }
    environments.push(vec![("BASHOPTS", "failglob:nullglob")]);
    for shell in &shells {
        for environment in &environments {
            // A checker that denies: its line comes through.
            let (code, said) = wrapped(shell, environment, &["/bin/sh", says_deny]);
            assert_eq!(code, Some(0), "{shell:?} {environment:?}");
            assert_eq!(said.trim_end(), denial, "{shell:?} {environment:?}");
            // A checker that is gone, or fails: the fixed question.
            for checker in [&["/nonexistent/checker"][..], &["/bin/sh", "-c", "exit 3"]] {
                let (code, said) = wrapped(shell, environment, checker);
                assert_eq!(code, Some(0), "{shell:?} {environment:?}");
                assert!(
                    said.contains("\"permissionDecision\":\"ask\"")
                        && said.contains("checker_failed"),
                    "{shell:?} {environment:?}: {said:?}"
                );
            }
        }
    }
}

// The shell of an entry that holds (`docs/SPEC.md`, "Mimir fragt im eigenen
// Fenster: halten statt fragen").

/// The production change this fails for: the shell that holds being
/// anything but the one that asks with its three places changed, or one of
/// the places not being found (then no entry holds at all).
#[test]
fn the_shell_that_holds_is_the_one_that_asks_but_for_three_places() {
    let holds = mimir_core::guard::hold_check_shell().expect("the three places are found");
    assert_ne!(holds, CHECK_SHELL);
    // The deadline of an entry that holds, and no other.
    let deadline = format!(
        "set -- \"$T\" -k 2 {} \"$@\";",
        mimir_core::guard::HOLD_DEADLINE_SECONDS
    );
    assert_eq!(holds.matches(&deadline).count(), 1, "{holds}");
    assert!(!holds.contains("-k 2 5 "));
    // The word for the checker, behind Mimir's two variables.
    assert_eq!(holds.matches(" MIMIR_HOLD=1 \"$@\" 2>/dev/null);").count(), 1);
    assert!(!CHECK_SHELL.contains("MIMIR_HOLD"));
    // A denial of its own, and the question of before behind it.
    assert_eq!(
        holds
            .matches("\\\"permissionDecision\\\":\\\"deny\\\"")
            .count(),
        1
    );
    assert_eq!(
        holds
            .matches("\\\"permissionDecision\\\":\\\"ask\\\"")
            .count(),
        1
    );
    // Put back, it is the one that asks to the byte.
    let back = holds
        .replacen(&deadline, "set -- \"$T\" -k 2 5 \"$@\";", 1)
        .replacen(" MIMIR_HOLD=1 \"$@\"", " \"$@\"", 1);
    let (head, tail) = back
        .split_once("esac; case \"${MIMIR_HOOK_SOCKET+s}${MIMIR_PANE_MARK:+m}\" in \"sm\") ")
        .expect("the case of a pane");
    let (_, tail) = tail
        .split_once("exit 0;; esac; ")
        .expect("the end of the case");
    assert_eq!(format!("{head}esac; {tail}"), CHECK_SHELL);
    // And its prefix is another one under the same name.
    let prefix = mimir_core::guard::hold_check_prefix("mimir-check").unwrap();
    assert_ne!(prefix, mimir_core::guard::check_prefix("mimir-check"));
    assert!(prefix.ends_with(" mimir-check "));
    assert!(!former_check_prefixes("mimir-check").contains(&prefix));
}

/// The production change this fails for: a word in the shell that holds
/// that a function from the environment can stand in for.
#[test]
fn every_bare_word_of_the_shell_that_holds_is_one_no_function_can_stand_in_for() {
    let holds = mimir_core::guard::hold_check_shell().unwrap();
    let words = bare_words(&holds);
    for word in &words {
        assert!(is_harmless(word), "{word} in {words:?}");
    }
    for word in ["[", "]", "test", "echo", "command", "true", "false", "type"] {
        assert!(!words.iter().any(|known| known == word), "{word}");
    }
    assert!(!holds.contains('['));
    assert!(!holds.contains('\''));
    assert!(!holds.contains('!'));
}

/// The production change this fails for: the shell that holds not telling
/// its checker that the entry holds, letting an agent say so in its place,
/// asking in a pane where the checker failed, or denying outside of one.
#[test]
fn the_shell_that_holds_tells_its_checker_and_denies_in_a_pane() {
    let holds = mimir_core::guard::hold_check_shell().unwrap();
    let place = tempfile::tempdir().unwrap();
    let mut shells = vec![Path::new("/bin/sh").to_path_buf()];
    if Path::new("/bin/bash").exists() {
        let as_sh = place.path().join("sh");
        std::os::unix::fs::symlink("/bin/bash", &as_sh).unwrap();
        shells.push(as_sh);
    }
    // A checker that says what it was told, as one line of a decision.
    let tells = place.path().join("tells");
    std::fs::write(
        &tells,
        "printf '{\"hookSpecificOutput\":\"%s\"}\\n' \"hold=${MIMIR_HOLD-unset} other=${OTHER-unset}\"\n",
    )
    .unwrap();
    let tells = tells.to_str().unwrap();
    let pane = [
        ("MIMIR_HOOK_SOCKET", "/run/user/1000/mimir-rs/hook.sock"),
        ("MIMIR_PANE_MARK", "0123456789abcdef0123456789abcdef"),
    ];
    for shell in &shells {
        // The word comes from the shell, whatever the agent exports; and
        // nothing else of the agent's environment comes through.
        for said_by_agent in ["0", "1", "yes"] {
            let variables = [("MIMIR_HOLD", said_by_agent), ("OTHER", "x")];
            let (code, said) = wrapped_in(&holds, shell, &variables, &["/bin/sh", tells]);
            assert_eq!(code, Some(0), "{shell:?}");
            assert_eq!(
                said.trim_end(),
                "{\"hookSpecificOutput\":\"hold=1 other=unset\"}",
                "{shell:?}"
            );
        }
        // The shell that asks says nothing of it.
        let (_, said) = wrapped(shell, &[("MIMIR_HOLD", "1")], &["/bin/sh", tells]);
        assert_eq!(
            said.trim_end(),
            "{\"hookSpecificOutput\":\"hold=unset other=unset\"}",
            "{shell:?}"
        );
        for checker in [&["/nonexistent/checker"][..], &["/bin/sh", "-c", "exit 3"]] {
            // In a pane of Mimir: a denial, never a question in the terminal.
            let (code, said) = wrapped_in(&holds, shell, &pane, checker);
            assert_eq!(code, Some(0), "{shell:?}");
            assert!(
                said.contains("\"permissionDecision\":\"deny\"")
                    && said.contains("checker_failed")
                    && !said.contains("\"ask\""),
                "{shell:?}: {said:?}"
            );
            assert_eq!(said.lines().count(), 1, "{said:?}");
            // Outside of one (a variable missing, or the mark empty): the
            // question of before.
            let emptied = [pane[0], ("MIMIR_PANE_MARK", "")];
            for outside in [&[][..], &pane[..1], &pane[1..], &emptied[..]] {
                let (code, said) = wrapped_in(&holds, shell, outside, checker);
                assert_eq!(code, Some(0), "{shell:?}");
                assert!(
                    said.contains("\"permissionDecision\":\"ask\"")
                        && said.contains("checker_failed")
                        && !said.contains("\"deny\""),
                    "{shell:?} {outside:?}: {said:?}"
                );
            }
        }
    }
}
