//! The reading of a command for its programs, piece by piece. The shared
//! list (`mimir-core/tests/data/bar_cases.json`, read by
//! `tests/program.rs`) holds the whole against the scripts of a host.

use super::*;

/// The words of each command of a line that is no pattern, as values.
fn commands(line: &str) -> Vec<Vec<String>> {
    read(line)
        .0
        .iter()
        .filter(|command| !command.pattern)
        .map(|command| {
            command
                .words
                .iter()
                .map(|word| word.text().to_owned())
                .collect()
        })
        .collect()
}

/// The names of the programs a command runs, in the order they are found.
fn programs(line: &str) -> Vec<String> {
    let (commands, _) = read(line);
    let mut names = Vec::new();
    for command in &commands {
        let mut found = Walk::default();
        walk(&command.words, 0, &mut found);
        for at in found.programs {
            names.push(base_name(command.words[at].text()).to_owned());
        }
    }
    names
}

/// The production change this fails for: a redirection, or the descriptor
/// in front of it, ending as a word of the command in `read`.
#[test]
fn a_redirection_is_no_word_of_a_command_wherever_it_stands() {
    for (line, words) in [
        ("2>/dev/null rm -rf x", vec!["rm", "-rf", "x"]),
        ("rm x 2>/dev/null", vec!["rm", "x"]),
        (
            "git 2>/dev/null push --force",
            vec!["git", "push", "--force"],
        ),
        ("git push 2>&1 --force", vec!["git", "push", "--force"]),
        (">out rm x", vec!["rm", "x"]),
        ("&>/dev/null rm x", vec!["rm", "x"]),
        ("{fd}>log make", vec!["make"]),
        ("cat <&3", vec!["cat"]),
        ("echo 2 > f", vec!["echo", "2"]),
        ("echo x2>f", vec!["echo", "x2"]),
    ] {
        assert_eq!(commands(line), vec![words], "{line}");
    }
}

/// The production change this fails for: `read` taking a comment, the text
/// of a here-document, arithmetic, the list of an array or the pattern of a
/// `case` for a command, or losing the command line inside a substitution.
#[test]
fn what_is_no_command_is_not_read_as_one_and_what_is_one_inside_is_handed_back() {
    assert_eq!(commands("# a\nmake # b\n# c"), vec![vec!["make"]]);
    assert_eq!(
        commands("cat > f <<'EOF'\n* item\n$X line\nEOF\nmake"),
        vec![vec!["cat"], vec!["make"]]
    );
    assert_eq!(commands("case x in a|b) ls;; *.c) make;; esac").len(), 3);
    assert_eq!(commands("arr=(*.txt $X)"), vec![vec!["arr=(*.txt $X)"]]);
    assert_eq!(
        commands("echo $((n * 2))"),
        vec![vec!["echo", "$((n * 2))"]]
    );
    let nested = |line: &str| read(line).1;
    assert_eq!(
        nested("echo \"a $(date +%s) b\" `id`"),
        vec!["date +%s", "id"]
    );
    assert_eq!(nested("cat <<EOF\n$(rm x)\nEOF"), vec!["rm x"]);
    assert_eq!(nested("cat <<'EOF'\n$(rm x)\nEOF"), Vec::<String>::new());
    assert_eq!(nested("echo $(( $(wc -l < f) + 1 ))"), vec!["wc -l < f"]);
    assert_eq!(nested("diff <(sort a) <(sort b)"), vec!["sort a", "sort b"]);
    // Two brackets that do not close together are two commands, not
    // arithmetic.
    assert_eq!(nested("echo $((ls); (id))"), vec!["(ls); (id)"]);
}

/// The production change this fails for: a form in `plain_program` that
/// takes a word no shell resolves to one known name for a program, or
/// refuses one of the two that every shell does.
#[test]
fn a_program_is_read_only_where_it_is_written_out() {
    for (raw, program) in [
        ("ls", "ls"),
        ("/bin/ls", "/bin/ls"),
        ("'ls'", "ls"),
        ("l\"s\"", "ls"),
        ("~/bin/tool", "~/bin/tool"),
        ("\"$HOME/bin/tool\"", "/bin/tool"),
        ("\"${dir}/run\"", "/run"),
        ("[", "["),
        ("[[", "[["),
    ] {
        assert_eq!(plain_program(raw).as_deref(), Some(program), "{raw}");
    }
    for raw in [
        "$X",
        "\"$X\"",
        "$HOME/bin/tool",
        "\"$HOME\"",
        "\"$HOME/bin/$tool\"",
        "\"$1/x\"",
        "l\\s",
        "l?",
        "l[s]",
        "*.sh",
        "{ls,-l}",
        "$'ls'",
        "=ls",
        "`id`",
        "$(id)",
        "a~b",
        "'a b'",
        "",
        "''",
    ] {
        assert_eq!(plain_program(raw), None, "{raw}");
    }
}

/// The production change this fails for: an option of a wrapper missing
/// from `TABLE` or read with the wrong number of words, a keyword or an
/// assignment not skipped, or `walk` not handing on a command line.
#[test]
fn a_command_is_followed_to_its_programs_through_what_stands_in_front() {
    for (line, names) in [
        ("time -p rm x", vec!["time", "rm"]),
        ("time -- rm x", vec!["time", "rm"]),
        ("! A=1 b[0]=2 C+=3 rm x", vec!["rm"]),
        ("env -i -u A B=1 rm x", vec!["env", "rm"]),
        ("env - rm x", vec!["env", "rm"]),
        ("sudo -u bob -g staff A=1 rm x", vec!["sudo", "rm"]),
        ("timeout -k 2 --signal=KILL 5 rm x", vec!["timeout", "rm"]),
        ("timeout --sig KILL 5 rm x", vec!["timeout", "rm"]),
        (
            "nice -n 5 nohup stdbuf -oL setsid -w rm x",
            vec!["nice", "nohup", "stdbuf", "setsid", "rm"],
        ),
        ("xargs -0 -n 1 -I{} rm {}", vec!["xargs", "rm"]),
        ("exec -a name rm x", vec!["exec", "rm"]),
        ("command -p rm x", vec!["command", "rm"]),
        ("command -v rm", vec!["command"]),
        ("busybox rm x", vec!["busybox", "rm"]),
        ("toybox rm x", vec!["toybox", "rm"]),
        ("find . -name x -exec rm {} ;", vec!["find", "rm"]),
        ("strace -o log rm x", vec!["strace", "log", "rm"]),
        ("flock /tmp/lock rm x", vec!["flock", "rm"]),
    ] {
        assert_eq!(programs(line), names, "{line}");
    }
    let lines = |line: &str| {
        let (commands, _) = read(line);
        let mut found = Walk::default();
        walk(&commands[0].words, 0, &mut found);
        found.lines
    };
    assert_eq!(lines("env -S'rm -rf x' y"), vec!["rm -rf x y"]);
    assert_eq!(lines("env --split-string='rm x'"), vec!["rm x"]);
    assert_eq!(lines("sudo bash -o pipefail -lc 'rm x' a"), vec!["rm x"]);
    assert_eq!(lines("eval rm 'x y'"), vec!["rm x y"]);
    assert_eq!(lines("su -c 'rm x' bob"), vec!["rm x"]);
    assert!(lines("bash build.sh x").is_empty());
}

/// The production change this fails for: a bound of `walk` or of
/// `unreadable_in` whose overflow is "readable".
#[test]
fn beyond_a_bound_of_this_reading_a_command_is_unreadable() {
    assert!(!is_unreadable(&"nohup ".repeat(MAX_WALK - 1)));
    assert!(is_unreadable(&format!(
        "{}ls",
        "nohup ".repeat(MAX_WALK + 1)
    )));
    assert!(!is_unreadable(&format!("{}ls", "eval ".repeat(MAX_DEPTH))));
    assert!(is_unreadable(&format!(
        "{}ls",
        "eval ".repeat(MAX_DEPTH + 1)
    )));
    assert!(is_unreadable(&"ls;".repeat(MAX_COMMANDS + 1)));
}
