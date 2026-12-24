//! How a line is read in its levels ([`super::levels`]).

use super::*;

fn texts(command: &str) -> Vec<(String, bool)> {
    levels(command)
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
    assert_eq!(levels(&deep).len(), 5001);
}
