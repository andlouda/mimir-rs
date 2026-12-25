//! How a line is read in its levels ([`super::levels`]).

use super::*;

fn texts(command: &str) -> Vec<(String, bool)> {
    levels(command, false)
        .levels
        .into_iter()
        .map(|level| (level.text, level.calculation))
        .collect()
}

/// The production change this fails for: cutting the line at blanks
/// before its substitutions are known, or dropping what stands inside a
/// calculation.
#[test]
fn a_line_is_read_in_its_levels_and_a_mark_stands_for_each_substitution() {
    assert_eq!(texts("echo hi"), [("echo hi".to_owned(), false)]);
    assert_eq!(
        texts("cat \"$(printf %s ~/.ss)h/config\""),
        [
            ("printf %s ~/.ss".to_owned(), false),
            ("cat \"$()h/config\"".to_owned(), false),
        ]
    );
    assert_eq!(
        texts("echo $(( $(cat a | wc -c) / 2 ))"),
        [
            ("cat a | wc -c".to_owned(), false),
            (" $() / 2 ".to_owned(), true),
            ("echo $N".to_owned(), false),
        ]
    );
    // A `)` in quotes does not end a substitution, and one of a
    // subshell or a case closes its own parenthesis only.
    assert_eq!(
        texts("echo $(echo \")\" ')' (a) b)/x"),
        [
            ("echo \")\" ')' (a) b".to_owned(), false),
            ("echo $()/x".to_owned(), false),
        ]
    );
    // `$((` that does not end in `))` is a substitution with a
    // subshell, as bash reads it.
    assert_eq!(
        texts("echo $((cat a) | wc)"),
        [
            ("cat a) | wc".to_owned(), false),
            ("echo $()".to_owned(), false)
        ]
    );
    // Backticks, and a substitution that is never closed.
    assert_eq!(
        texts("cat ~/`printf .ss`h/x"),
        [
            ("printf .ss".to_owned(), false),
            ("cat ~/$()h/x".to_owned(), false),
        ]
    );
    assert_eq!(
        texts("cat ~/$(printf a b"),
        [
            ("printf a b".to_owned(), false),
            ("cat ~/$()".to_owned(), false)
        ]
    );
    // Depth costs nothing: no level is read twice, and none is lost.
    let deep = format!("{}x{}", "$(".repeat(5000), ")".repeat(5000));
    assert_eq!(levels(&deep, false).levels.len(), 5001);
    assert_eq!(levels(&deep, true).levels.len(), 5001);
}

/// Finding J13 of the review of 24 December 2026: the line was read
/// without its quotes, so a backtick in single quotes paired with a real
/// one and the path between them fell apart; and the `)` of a pattern of
/// `case` ended a substitution.
///
/// The production change this fails for: opening a level inside single
/// quotes of the line where quotes are followed, counting a variable that
/// stands in them, or taking a `)` inside a `case` for the certain end of
/// a substitution.
#[test]
fn single_quotes_on_the_line_are_followed_and_an_end_that_cannot_be_told_is_said() {
    let line = |command: &str| {
        let read = levels(command, true);
        (read.levels.last().unwrap().text.clone(), read.unsure)
    };
    // Nothing in single quotes opens a level or is a variable.
    assert_eq!(
        line("echo '`'; cat ~/.ss`:`$x/id"),
        ("echo '_'; cat ~/.ss$()$x/id".to_owned(), false)
    );
    assert_eq!(
        line("awk '{print $1\"/\"$2}' f"),
        ("awk '{print _1\"/\"_2}' f".to_owned(), false)
    );
    // In double quotes both still mean what they mean.
    assert_eq!(
        line("echo \"it's $(pwd)/x\""),
        ("echo \"it's $()/x\"".to_owned(), false)
    );
    // Without regard to quotes the same line is read as a second shell
    // would read what stands in them.
    assert_eq!(levels("sh -c 'cat $(printf a)/b'", false).levels.len(), 2);
    assert_eq!(levels("sh -c 'cat $(printf a)/b'", true).levels.len(), 1);
    // A `case` inside a substitution.
    assert!(line("cat \"$(case x in x) printf %s ~/.ss;; esac)h/config\"").1);
    assert!(!line("cat \"$(printf %s a)b\"").1);
    assert!(builds_a_path(
        "cat \"$(case x in x) printf %s ~/.ss;; esac)h/config\"",
        None
    ));
    assert!(builds_a_path("echo '`'; cat ~/.ss`:`$x/id_ed25519", None));
    // `trap` and `alias` run what stands in their single quotes later, in
    // the same shell (finding K14 of the review of the second pass).
    for command in [
        "trap 'cat ~/.ss$x/config' 0",
        "alias k='cat ~/.ss$x/config'",
    ] {
        assert!(builds_a_path(command, None), "{command}");
    }
    assert!(!builds_a_path("awk '{print $1\"/.ss\"$2}' f", None));
}

/// Finding J12: what asks is what a variable can hide, not every variable
/// behind the first part of a path.
///
/// The production change this fails for: a `/` or `:` inside `${…}`
/// cutting a word, a list judged as one path, a variable in single quotes
/// counted where nobody reads them again, or a part that can be `.ssh`, a
/// key or one of Mimir's directories behind a variable no longer asked
/// about.
#[test]
fn a_word_asks_where_a_variable_can_hide_a_protected_name() {
    let nowhere = Bases::default();
    // Each variable is written here as `?`, to tell it from a wildcard
    // that stands in the word itself.
    let marked = |word: &str| with_wildcards(word).replace(ANYTHING, "?");
    assert_eq!(marked("\"$HOME/$d/config\""), "~/?/config");
    assert_eq!(marked("${f##*/}"), "?");
    assert_eq!(marked("${XDG_DATA_HOME:-$HOME/.local/share}/x"), "?/x");
    assert_eq!(marked("~/.ss$()h/`x`"), "~/.ss?h/?x?");
    assert_eq!(marked("a$/b\\$c/$'d'/$$"), "a$/b$c/d/?");
    assert_eq!(marked("~/*/$f"), "~/*/?");
    for word in [
        "~/$a$b/x",
        "$a$b/x",
        "src/${a}$(printf b)",
        "~/.ss$()/config",
        "\"$()h/config\"",
        "~/.ss${x}/id_ed${y}",
        "\"$HOME/$d/config\"",
        "--directory=/home/dev/$x",
        "~/.$name/config",
        "backup/id_ed$n",
        "~/.config/$app/x.json",
        "$dir/mimir-$x/y",
        "/etc/$d/sshd_config",
        "/etc/ss$x/sshd_config",
        "/data:$HOME/$d:/x",
        "keys/$name.pem",
    ] {
        assert!(is_built(word, false, &nowhere), "{word}");
    }
    for word in [
        "PATH=\"$HOME/.cargo/bin:$PATH\"",
        "PATH=$PATH:/usr/local/bin",
        "\"$PWD\":/app",
        "name=\"${f##*/}\"",
        "dir=${p%/*}",
        "${x/a/b}",
        "\"s/$old/$new/\"",
        "\"$BASE/api/$id\"",
        "\"$out/$f\"",
        "logs/$().log",
        "\"$()/..\"",
        "\"$()\"/x",
        "src/$f",
        "$HOME/notes",
        "/home/$USER/project",
        "/tmp/build-$$/x",
        "out/$name.$ext",
        "bin/${tool}.sh",
        "https://example.org/$a/$b",
        "/var/log/$svc/x.log",
        "s/a$/b/",
        // A wildcard of the shell is no variable: other rules read it.
        "~/*/x",
        "/etc/*/x.conf",
        "src/**/x.rs",
    ] {
        assert!(!is_built(word, false, &nowhere), "{word}");
    }
    // In a calculation a `/` divides.
    assert!(!is_built("$total/$n", true, &nowhere));
    assert!(is_built("~/.ss$x/id", true, &nowhere));
}

/// Finding K7 of the review of the second pass: a variable alone asked at
/// any depth below a home, so an agent that writes absolute paths in its
/// project was asked at each (`wc -l /home/dev/proj/crates/$c/src/lib.rs`),
/// and a relative path never asked, so from a working directory that is
/// the home `cat .config/$m/ssh_profile/x.json` went through.
///
/// The production change this fails for: asking for a variable alone
/// anywhere but directly below a home, `.local`, a directory of the
/// user's data or `/etc` (`lies_where_names_lie`), or reading a relative
/// piece without the directories its command runs in (`Bases`).
#[test]
fn a_variable_alone_asks_directly_below_where_protected_names_lie() {
    let nowhere = Bases::default();
    for word in [
        "~/$d",
        "~/$d/config",
        "\"$HOME/$d/config\"",
        "/home/dev/$x",
        "/root/$x/y",
        "~dev/$x",
        "~/.local/$x/mimir-rs",
        "~/.local/share/$m/vault.json",
        "~/.config/$app",
        "~/.cache/$app/x",
        "/run/user/1000/$m/hook.sock",
        "/etc/$d/x.conf",
        "~/./x/../$d/config",
    ] {
        assert!(is_built(word, false, &nowhere), "{word}");
    }
    for word in [
        "/home/dev/proj/crates/$c/src/lib.rs",
        "~/proj/target/$profile",
        "\"$HOME/work/$repo/README.md\"",
        "/home/dev/builds/$ver/",
        "~/.config/git/$name",
        "~/.local/share/app/$x",
        "/etc/nginx/$site.conf",
        "/etc/nginx/sites/$site",
        "/home/$USER/project",
        "/srv/$app/x",
        ".config/$m/x",
        "crates/$c/src/lib.rs",
    ] {
        assert!(!is_built(word, false, &nowhere), "{word}");
    }
    // A relative piece, from where the command runs.
    let home = Bases::of(Some("/home/dev"));
    let also_home = Bases::of(Some("~"));
    let project = Bases::of(Some("/home/dev/project"));
    for word in [
        ".config/$m/ssh_profile/x.json",
        ".local/share/$m/vault.json",
        "./$d/config",
        ".config/$app",
    ] {
        assert!(is_built(word, false, &home), "{word}");
        assert!(is_built(word, false, &also_home), "{word}");
        assert!(!is_built(word, false, &project), "{word}");
    }
    for word in ["notes/$f", "proj/crates/$c/src/lib.rs", "$dir/$f"] {
        assert!(!is_built(word, false, &home), "{word}");
    }
    assert!(is_built("../$d/config", false, &project));
    // On a line: from the directory of the call, and from one the
    // command changes to before the word.
    let home = Some("/home/dev");
    let project = Some("/home/dev/project");
    for (directory, command, wanted) in [
        (
            home,
            "m=$(ls .config | sed -n 3p); cat .config/$m/ssh_profile/x.json",
            true,
        ),
        (project, "cd ~ && cat .config/$m/x", true),
        (
            project,
            "cd \"$HOME\"; cat .local/share/$m/vault.json",
            true,
        ),
        (project, "cat .config/$m/x", false),
        (None, "cat .config/$m/x", false),
        (
            home,
            "for c in core ui; do wc -l /home/dev/proj/crates/$c/src/lib.rs; done",
            false,
        ),
    ] {
        assert_eq!(builds_a_path(command, directory), wanted, "{command}");
    }
}
