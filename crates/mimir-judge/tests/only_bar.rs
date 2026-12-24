//! What was found for a call is returned by rank (finding K4 of the review
//! of the second pass, 24 December 2026; `docs/SPEC.md`, "Was der prüfende
//! Hook auf einem Host tut"). On a host whose hook decides nothing but its
//! bar list and whose agents work on their own, "not read to its end" is no
//! decision, and "can change the hook's files" is a denial: the first must
//! never stand in front of the second, whichever part of a line or
//! whichever field each was found in. The same list holds the two scripts
//! (`mimir-core/tests/guard_scripts_second.rs`).

use mimir_judge::call::{verdict, verdict_only_bar, Call, Decision};

/// The cases of the shared list `only_bar`.
fn cases() -> Vec<serde_json::Value> {
    let all: serde_json::Value = serde_json::from_str(include_str!(
        "../../mimir-core/tests/data/ssh_file_forms.json"
    ))
    .unwrap();
    all["only_bar"].as_array().expect("the list").clone()
}

/// The production change this fails for: `verdict_only_bar` taking the
/// first danger of a judgment instead of the strongest (`call::REACHES`),
/// or a bound of the judge that ends the reading of the rest of the line.
#[test]
fn on_a_host_with_only_a_bar_list_a_tail_that_is_not_read_hides_no_denial() {
    let bar = vec![vec!["terraform".to_owned()]];
    let all = cases();
    assert!(all.len() >= 5);
    for case in &all {
        let call = Call {
            tool: "Bash",
            fields: vec![("command", case["command"].as_str().unwrap().to_owned())],
        }
        .in_directory(Some(case["cwd"].as_str().unwrap()));
        let told = verdict_only_bar(&call, &bar, true);
        assert_eq!(
            told.decision.word(),
            case["decision"].as_str().unwrap(),
            "{case}"
        );
        if told.decision == Decision::Deny {
            assert_eq!(told.rule, case["rule"].as_str().unwrap(), "{case}");
        }
        // With somebody there to answer, each of them is asked about or
        // nothing, never denied: none names an SSH file.
        let told = verdict_only_bar(&call, &bar, false);
        assert_ne!(told.decision, Decision::Deny, "{case}");
    }
}

/// The same across the fields of a file tool: the pattern of Glob has
/// braces beyond counting, its path can stand for `.ssh`. Before, the
/// first field that asked gave the rule (`find_map`), and that was
/// `undecided`: no decision where nobody answers.
///
/// The production change this fails for: `call::verdict` naming the
/// question of the first field instead of the strongest (`foremost`).
#[test]
fn the_strongest_question_of_all_fields_of_a_file_tool_is_the_one_asked() {
    let glob = Call {
        tool: "Glob",
        fields: vec![
            ("pattern", "{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}".to_owned()),
            ("path", "~/.*/config".to_owned()),
        ],
    };
    let told = verdict(&glob, &[]);
    assert_eq!((told.decision, told.rule), (Decision::Ask, "hidden_glob"));
    let told = verdict_only_bar(&glob, &[], true);
    assert_eq!((told.decision, told.rule), (Decision::Deny, "hidden_glob"));
    // Alone, the braces are what they were: asked about, and no decision
    // where nobody answers.
    let braces = Call {
        tool: "Glob",
        fields: vec![("pattern", "{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}".to_owned())],
    };
    let told = verdict(&braces, &[]);
    assert_eq!((told.decision, told.rule), (Decision::Ask, "undecided"));
    assert_eq!(
        verdict_only_bar(&braces, &[], true).decision,
        Decision::None
    );
}
