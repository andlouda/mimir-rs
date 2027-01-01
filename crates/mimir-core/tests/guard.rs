//! The checking hook as the core judges it (docs/SPEC.md, "Hooks prüfen
//! (PreToolUse)"): the one case table, the property that it never answers
//! `allow`, the strict reading of what a host sends, the bounds, and the
//! rules for `permissions.deny` that come with the setup.
//!
//! Pure: no socket, no program, no file but the case table.

use std::time::{Duration, Instant};

use mimir_core::guard::{
    self, Call, CheckLine, CheckRate, Decision, Verdict, DENY_RULES, MATCHER,
    MAX_CHECKS_PER_SECOND, MAX_CHECK_LINE, RULES, TOOLS,
};
use mimir_proto::PaneId;
use serde_json::{json, Value};

/// The case table shared with the tests of the scripts on the host and of
/// `mimir-hook check`.
const CASES: &str = include_str!("data/guard_cases.json");

const MARK: &str = "0123456789abcdef0123456789abcdef";

pub struct Case {
    pub tool: String,
    pub input: Value,
    pub decision: Decision,
    pub rule: Option<String>,
}

fn table() -> (Vec<Vec<String>>, Vec<Case>) {
    let table: Value = serde_json::from_str(CASES).expect("the case table is JSON");
    let own = table["own"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pattern| {
            pattern
                .as_array()
                .unwrap()
                .iter()
                .map(|word| word.as_str().unwrap().to_owned())
                .collect()
        })
        .collect();
    let cases = table["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| Case {
            tool: case["tool"].as_str().unwrap().to_owned(),
            input: case["input"].clone(),
            decision: Decision::from_word(case["decision"].as_str().unwrap())
                .expect("a decision of the three"),
            rule: case["rule"].as_str().map(str::to_owned),
        })
        .collect();
    // The table is the truth of the tests that loop over it: emptied, it
    // would pass each of them (finding TQ-13). The floors are what it held
    // on 25 December 2026, for the whole and for each decision.
    let cases: Vec<Case> = cases;
    assert!(cases.len() >= 84, "only {} cases", cases.len());
    for (decision, least) in [
        (Decision::Deny, 34),
        (Decision::Ask, 33),
        (Decision::None, 17),
    ] {
        let of_it = cases
            .iter()
            .filter(|case| case.decision == decision)
            .count();
        assert!(of_it >= least, "only {of_it} cases of {decision:?}");
    }
    (own, cases)
}

#[test]
fn every_case_of_the_table_gets_its_verdict_from_the_core() {
    let (own, cases) = table();
    assert!(cases.len() >= 40, "the table is the one place for cases");
    for case in &cases {
        let call = Call::from_tool_input(&case.tool, &case.input)
            .unwrap_or_else(|| panic!("{} is a tool the hook checks", case.tool));
        let verdict = guard::verdict(&call, &own);
        assert_eq!(
            verdict.decision, case.decision,
            "{} {}",
            case.tool, case.input
        );
        match (&case.rule, case.decision) {
            (Some(rule), _) => assert_eq!(verdict.rule, rule, "{} {}", case.tool, case.input),
            (None, Decision::None) => assert_eq!(verdict, Verdict::NONE),
            (None, _) => panic!("a case that decides names its rule: {}", case.input),
        }
        // What the hook hands over is exactly what the core said.
        let line = verdict.answer_line();
        assert_eq!(Verdict::parse_answer(line.as_bytes()), Some(verdict));
    }
}

#[test]
fn every_kind_of_verdict_is_in_the_table() {
    let (_, cases) = table();
    for decision in [Decision::Deny, Decision::Ask, Decision::None] {
        assert!(cases.iter().any(|case| case.decision == decision));
    }
    for tool in TOOLS {
        assert!(
            cases.iter().any(|case| case.tool == tool),
            "{tool} has a case"
        );
    }
    // The wrappers and the user's own pattern are in it.
    for needle in ["sudo ", "env ", "bash -c", "eval ", "-exec", "deploy prod"] {
        assert!(
            cases.iter().any(|case| case.input["command"]
                .as_str()
                .is_some_and(|c| c.contains(needle))),
            "{needle}"
        );
    }
}

#[test]
fn the_matcher_is_an_exact_list_of_the_tools() {
    // Letters and `|` only: Claude Code reads it as a list, not a pattern.
    assert!(MATCHER
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'|'));
    assert_eq!(MATCHER.split('|').collect::<Vec<_>>(), TOOLS);
}

#[test]
fn only_the_judged_fields_are_taken_and_never_the_content() {
    let write = json!({"file_path": "/a/b.rs", "content": "SECRET-CONTENT"});
    let call = Call::from_tool_input("Write", &write).unwrap();
    assert_eq!(call.field("file_path"), Some("/a/b.rs"));
    assert_eq!(call.field("content"), None);
    let line = String::from_utf8(call.check_line(Some(MARK))).unwrap();
    assert!(!line.contains("SECRET-CONTENT"), "{line}");
    assert!(line.ends_with('\n'));
    let bash = json!({"command": "ls", "description": "SECRET-DESCRIPTION", "timeout": 5});
    let line = String::from_utf8(
        Call::from_tool_input("Bash", &bash)
            .unwrap()
            .check_line(None),
    )
    .unwrap();
    assert!(!line.contains("SECRET-DESCRIPTION"), "{line}");
    // Grep's pattern is text to search for, not a path: not sent.
    let grep = json!({"pattern": "SECRET-PATTERN", "path": "/src", "glob": "*.rs"});
    let line = String::from_utf8(
        Call::from_tool_input("Grep", &grep)
            .unwrap()
            .check_line(None),
    )
    .unwrap();
    assert!(!line.contains("SECRET-PATTERN"), "{line}");
    // A tool the hook does not check is no call.
    assert!(Call::from_tool_input("WebFetch", &json!({"url": "x"})).is_none());
    // The Debug form shows no text.
    let shown = format!(
        "{:?}",
        Call::from_tool_input("Bash", &json!({"command": "cat ~/.ssh/id_rsa"})).unwrap()
    );
    assert!(!shown.contains("id_rsa"), "{shown}");
}

#[test]
fn a_line_the_hook_sends_is_read_back_as_the_same_call() {
    let (own, cases) = table();
    for case in &cases {
        let call = Call::from_tool_input(&case.tool, &case.input).unwrap();
        let line = call.check_line(Some(MARK));
        let line = line.strip_suffix(b"\n").unwrap();
        match guard::read_check_line(line) {
            CheckLine::Check {
                mark,
                call: read,
                mode,
                id,
            } => {
                assert_eq!((mode, id), (None, None));
                assert_eq!(
                    mark.map(|mark| mark.as_str().to_owned()).as_deref(),
                    Some(MARK)
                );
                assert_eq!(read, call);
                assert_eq!(guard::verdict(&read, &own).decision, case.decision);
            }
            other => panic!("not read back: {other:?}"),
        }
    }
}

#[test]
fn what_is_not_exactly_a_check_is_asked_about_never_let_through() {
    let unreadable = Verdict::ask("unreadable");
    for line in [
        // No version at all, a field too many, a tool not on the list.
        r#"{"v":0,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#,
        r#"{"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#,
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}},"extra":1}"#,
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"more":1}}"#,
        r#"{"v":1,"check":{"tool_name":"WebFetch","tool_input":{"url":"x"}}}"#,
        r#"{"v":1,"check":{"tool_name":"bash","tool_input":{"command":"ls"}}}"#,
        // A field the tool has no place for, or of another type.
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls","content":"x"}}}"#,
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":7}}}"#,
        r#"{"v":1,"check":{"tool_name":"Read","tool_input":{"file_path":["/a"]}}}"#,
        // Bash without its command.
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{}}}"#,
        r#"{"v":1,"check":{"tool_name":"Bash"}}"#,
        r#"{"v":1,"check":"Bash"}"#,
        r#"{"v":1,"check":{"tool_name":"Read","tool_input":{"file_path":"/a\u0000b"}}}"#,
    ] {
        match guard::read_check_line(line.as_bytes()) {
            CheckLine::Unreadable(verdict) => assert_eq!(verdict, unreadable, "{line}"),
            other => panic!("{line}: {other:?}"),
        }
    }
    // A line that is no check is left to the reading of events.
    for line in [
        r#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","event":{"hook_event_name":"Stop"}}"#,
        "not json",
        "[1,2]",
        "",
    ] {
        assert!(
            matches!(
                guard::read_check_line(line.as_bytes()),
                CheckLine::NotACheck
            ),
            "{line}"
        );
    }
    // A mark that is no mark makes no pane, but the call is judged.
    let line =
        r#"{"v":1,"mark":"nope","check":{"tool_name":"Bash","tool_input":{"command":"rm x"}}}"#;
    match guard::read_check_line(line.as_bytes()) {
        CheckLine::Check { mark, call, .. } => {
            assert!(mark.is_none());
            assert_eq!(guard::verdict(&call, &[]), Verdict::ask("rm"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_answer_is_one_line_of_fixed_words() {
    assert_eq!(Verdict::deny("ssh_files").answer_line(), "deny ssh_files\n");
    assert_eq!(Verdict::ask("rm").answer_line(), "ask rm\n");
    assert_eq!(Verdict::NONE.answer_line(), "none\n");
    // Auto mode of the pane: a word of its own on this machine, and on a
    // host the one its scripts know.
    assert_eq!(Verdict::AUTO.answer_line(), "auto\n");
    assert_eq!(Verdict::AUTO.host_answer_line(), "none\n");
    assert_eq!(Verdict::parse_answer(b"auto\n"), Some(Verdict::AUTO));
    for told in [
        &b"auto x\n"[..],
        b"ask pane_auto\n",
        b"deny pane_auto\n",
        b"none pane_auto\n",
    ] {
        assert_ne!(Verdict::parse_answer(told), Some(Verdict::AUTO), "{told:?}");
    }
    for told in [
        &b"allow x\n"[..],
        b"deny\n",
        b"ask rm extra\n",
        b"ask RM\n",
        b"ask ../x\n",
        b"ask unknown_rule_word\n",
        b"none \n",
        b"",
        b"\xff\n",
    ] {
        assert_eq!(Verdict::parse_answer(told), None, "{told:?}");
    }
    // Every rule is a plain word that fits the reason.
    for rule in RULES {
        assert!(
            (1..=32).contains(&rule.len())
                && rule
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
            "{rule}"
        );
    }
}

#[test]
fn the_output_for_claude_code_names_the_decision_and_the_rule_and_is_never_allow() {
    let deny = guard::hook_output(&Verdict::deny("ssh_files")).unwrap();
    let parsed: Value = serde_json::from_str(&deny).unwrap();
    let output = &parsed["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "PreToolUse");
    assert_eq!(output["permissionDecision"], "deny");
    assert!(output["permissionDecisionReason"]
        .as_str()
        .unwrap()
        .contains("ssh_files"));
    let ask = guard::hook_output(&Verdict::ask("rm")).unwrap();
    assert!(ask.contains(r#""permissionDecision":"ask""#), "{ask}");
    // No decision: nothing at all, so that Claude Code's own rules apply.
    assert_eq!(guard::hook_output(&Verdict::NONE), None);
}

/// A small generator of hostile text, the same every run.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn text(&mut self, most: usize) -> String {
        const PIECES: [&str; 24] = [
            "rm", " ", "'", "\"", "\\", "$(", ")", "`", ";", "&&", "|", "\n", "~/.ssh", "id_rsa",
            "sudo", "bash -c", "eval", "\u{202e}", "\0", "{", "}", "*", "ä", "-i",
        ];
        let length = (self.next() as usize) % most;
        let mut text = String::new();
        while text.len() < length {
            text.push_str(PIECES[(self.next() as usize) % PIECES.len()]);
        }
        text
    }
}

#[test]
fn no_input_whatever_ever_makes_the_hook_allow() {
    let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
    let own = vec![vec!["deploy".to_owned()]];
    for round in 0..3000 {
        let text = noise.text(if round % 100 == 0 { 8192 } else { 200 });
        for tool in TOOLS {
            let input = match tool {
                "Bash" => json!({ "command": text }),
                "NotebookEdit" => json!({ "notebook_path": text }),
                "Glob" => json!({ "pattern": text, "path": text }),
                "Grep" => json!({ "path": text, "glob": text }),
                _ => json!({ "file_path": text }),
            };
            let call = Call::from_tool_input(tool, &input).unwrap();
            let verdict = guard::verdict(&call, &own);
            assert!(RULES.contains(&verdict.rule) || verdict == Verdict::NONE);
            let line = verdict.answer_line();
            assert!(!line.contains("allow"));
            // Whatever the line on the socket, it is read without a panic
            // and never as anything but a check, an event or "ask".
            let raw = format!(
                r#"{{"v":1,"check":{{"tool_name":"{tool}","tool_input":{{"command":{text:?}}}}}}}"#
            );
            let _ = guard::read_check_line(raw.as_bytes());
            let _ = guard::read_check_line(text.as_bytes());
        }
    }
    // There is no word for allow at all.
    assert_eq!(Decision::from_word("allow"), None);
}

#[test]
fn a_line_longer_than_the_bound_is_not_judged_but_asked_about() {
    let long = "a".repeat(MAX_CHECK_LINE + 1);
    let line =
        format!(r#"{{"v":1,"check":{{"tool_name":"Bash","tool_input":{{"command":"{long}"}}}}}}"#);
    match guard::read_check_line(line.as_bytes()) {
        CheckLine::Unreadable(verdict) => assert_eq!(verdict, Verdict::ask("too_long")),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_hostile_command_of_the_largest_size_is_judged_within_the_bound() {
    // As many wrappers as fit: each looks through the next words.
    let mut command = String::new();
    while command.len() + 5 < MAX_CHECK_LINE - 256 {
        command.push_str("sudo ");
    }
    let call = Call::from_tool_input("Bash", &json!({ "command": command })).unwrap();
    let started = Instant::now();
    let verdict = guard::verdict_within(
        call,
        mimir_core::access::PatternReading::default(),
        guard::JUDGE_PATIENCE,
    )
    .await;
    assert!(
        started.elapsed() < guard::JUDGE_PATIENCE + Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    // Whatever came of it, it asks.
    assert_eq!(verdict.decision, Decision::Ask);
}

#[test]
fn each_pane_has_twenty_checks_a_second() {
    let start = Instant::now();
    let mut rate = CheckRate::default();
    let pane = Some(PaneId(3));
    for _ in 0..MAX_CHECKS_PER_SECOND {
        assert!(rate.take(pane, start));
    }
    assert!(!rate.take(pane, start));
    // Another pane has its own.
    assert!(rate.take(Some(PaneId(4)), start));
    // The next second has room again.
    assert!(rate.take(pane, start + Duration::from_secs(1)));
    // Lines without a pane share one bucket.
    for _ in 0..MAX_CHECKS_PER_SECOND {
        assert!(rate.take(None, start));
    }
    assert!(!rate.take(None, start));
}

#[test]
fn the_rules_for_permissions_go_in_and_out_and_leave_the_rest() {
    assert_eq!(DENY_RULES.len(), 16);
    for rule in DENY_RULES {
        assert!(
            rule.starts_with("Read(") || rule.starts_with("Edit("),
            "{rule}"
        );
    }
    for pattern in ["~/.ssh/**", "//etc/ssh/**", "**/id_ed25519*", "**/*.pem"] {
        assert!(DENY_RULES.contains(&format!("Read({pattern})").as_str()));
        assert!(DENY_RULES.contains(&format!("Edit({pattern})").as_str()));
    }
    // None before: none after.
    let added = guard::add_deny_rules(&Value::Null).unwrap();
    assert!(guard::has_deny_rules(&added));
    assert_eq!(guard::remove_deny_rules(&added), Value::Null);
    // The user's own permissions stay, in their order.
    let own =
        json!({"allow": ["Bash(git status)"], "deny": ["Read(./.env)"], "defaultMode": "default"});
    let added = guard::add_deny_rules(&own).unwrap();
    assert_eq!(added["allow"], own["allow"]);
    assert_eq!(added["deny"][0], "Read(./.env)");
    assert_eq!(
        added["deny"].as_array().unwrap().len(),
        1 + DENY_RULES.len()
    );
    assert_eq!(guard::remove_deny_rules(&added), own);
    // Twice is once.
    assert_eq!(guard::add_deny_rules(&added).unwrap(), added);
    // A rule the user wrote that Mimir also writes is not doubled. Whose it
    // is says the file from before Mimir, and with it the rule stays where
    // Mimir's go (changed on 25 December 2026, finding M1 of the audit of
    // the hooks on hosts: the comment here said "it cannot be told apart",
    // and a removal took the user's rule with Mimir's).
    let shared = json!({"deny": ["Read(~/.ssh/**)"]});
    let added = guard::add_deny_rules(&shared).unwrap();
    assert_eq!(added["deny"].as_array().unwrap().len(), DENY_RULES.len());
    let before = serde_json::to_vec(&json!({"permissions": shared})).unwrap();
    let without = guard::remove_own_deny_rules(&added, guard::RulesBefore::File(&before));
    assert_eq!(without.permissions, shared);
    assert_eq!(without.why, Some(guard::RulesKeptWhy::YoursBefore));
    // Permissions of a shape Mimir does not write are not touched.
    assert!(guard::add_deny_rules(&json!({"deny": "Read(x)"})).is_err());
    assert!(guard::add_deny_rules(&json!(["x"])).is_err());
}

/// The core reads the permission mode of an agent in a line of version 3
/// and nowhere else, as one of the words the hooks send.
///
/// The production change this fails for: taking any text for a mode (it
/// would stand on a page and in the record as an agent wrote it), taking one
/// in an older line, or a list of words that differs between the hooks and
/// the window.
#[test]
fn a_permission_mode_is_one_of_a_closed_list_and_only_in_its_version() {
    use mimir_judge::call::PERMISSION_MODES;
    use mimir_proto::PermissionMode;
    let words: Vec<&str> = PermissionMode::ALL.map(PermissionMode::word).to_vec();
    assert_eq!(words, PERMISSION_MODES);
    let call = Call::from_tool_input("Bash", &json!({"command": "ls"})).unwrap();
    for word in PERMISSION_MODES {
        let wire = serde_json::to_value(PermissionMode::from_word(word)).unwrap();
        assert_eq!(wire, word);
        let line = call.moded_check_line(Some(MARK), word);
        match guard::read_check_line(line.strip_suffix(b"\n").unwrap()) {
            CheckLine::Check {
                mode, call: read, ..
            } => {
                assert_eq!(mode, PermissionMode::from_word(word));
                assert_eq!(read, call, "no rule sees the mode");
            }
            other => panic!("{word}: {other:?}"),
        }
    }
    for line in [
        r#"{"v":3,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#,
        r#"{"v":3,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"permission_mode":"x"}}"#,
        r#"{"v":3,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"permission_mode":7}}"#,
        r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"permission_mode":"plan"}}"#,
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"permission_mode":"plan"}}"#,
    ] {
        match guard::read_check_line(line.as_bytes()) {
            CheckLine::Unreadable(verdict) => {
                assert_eq!(verdict, Verdict::ask("unreadable"), "{line}");
            }
            other => panic!("{line}: {other:?}"),
        }
    }
}

/// Finding L1 of the review of `0f95595d..bd596304`. The production change this
/// fails for: the id of the call being lost on its way, taken in another form
/// or in an older line, or a line that has to name its call doing without.
#[test]
fn a_line_names_its_call_in_its_version_alone() {
    let call = Call::from_tool_input("Bash", &json!({"command": "ls"})).unwrap();
    let call = call.in_directory(Some("/home/dev/project"));
    for mode in [None, Some("plan")] {
        let line = call.named_check_line(Some(MARK), mode, "toolu_01");
        match guard::read_check_line(line.strip_suffix(b"\n").unwrap()) {
            CheckLine::Check {
                mark,
                call: read,
                mode: said,
                id,
            } => {
                assert!(mark.is_some());
                assert_eq!(read, call, "no rule sees the id");
                assert_eq!(said.map(mimir_proto::PermissionMode::word), mode);
                assert_eq!(id.as_deref(), Some("toolu_01"));
            }
            other => panic!("{mode:?}: {other:?}"),
        }
    }
    for (version, about) in [
        ("4", r#""call":"a b","#),
        ("4", r#""call":7,"#),
        ("4", ""),
        ("3", r#""call":"toolu_01","#),
        ("1", r#""call":"toolu_01","#),
    ] {
        let line = format!(
            r#"{{"v":{version},{about}"check":{{"tool_name":"Bash","tool_input":{{"command":"ls"}},"permission_mode":"plan"}}}}"#
        );
        match guard::read_check_line(line.as_bytes()) {
            CheckLine::Unreadable(verdict) => {
                assert_eq!(verdict, Verdict::ask("unreadable"), "{line}");
            }
            other => panic!("{line}: {other:?}"),
        }
    }
    let newer = r#"{"v":5,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#;
    match guard::read_check_line(newer.as_bytes()) {
        CheckLine::Unreadable(verdict) => assert_eq!(verdict, Verdict::ask(guard::NEWER)),
        other => panic!("{other:?}"),
    }
}
