//! What the reporting command on a host is made of: the ids it takes from
//! the input of Claude Code, the bound on what it reads, and that nothing
//! else of the input is named in it (`docs/SPEC.md`, "Hooks über SSH", "Was
//! den Host verlässt"; audit finding A1, review finding AS-2).
//!
//! These read the text of the command. What the command does with a real
//! input is in `tests/hooks_host_ids.rs`, which runs it with the shell and
//! the interpreters of this machine.

use serde_json::{json, Value};

use super::{
    add_recommended, hook_command, is_mimirs, is_on, mark, remove_recommended, HookSender,
    HOOK_SCRIPT, MAX_REPORT_INPUT, PERL_SEND, PYTHON_SEND, RECORD_SHELL,
};
use crate::claude_hooks::{self, shell_word};
use mimir_proto::HookSenderKind;

/// The fixture of every form of an entry (`mark`).
const FORMS: &str = include_str!("../../tests/data/host_entry_forms.json");

/// The four fields of the input a sender may name, and no other.
const FIELDS: [&str; 4] = ["tool_use_id", "agent_id", "session_id", "source"];

/// Fields of the input of Claude Code that hold what an agent or the user
/// wrote, or where: none of them may stand in a sender.
const NEVER: [&str; 12] = [
    "tool_name",
    "tool_input",
    "tool_response",
    "prompt",
    "last_assistant_message",
    "message",
    "transcript_path",
    "cwd",
    "command",
    "file_path",
    "agent_type",
    "reason",
];

fn perl() -> HookSender {
    HookSender {
        kind: HookSenderKind::Perl,
        path: "/usr/bin/perl".to_owned(),
    }
}

fn python() -> HookSender {
    HookSender {
        kind: HookSenderKind::Python3,
        path: "/usr/bin/python3".to_owned(),
    }
}

/// Every word of lower-case letters and `_` that stands between two
/// double quotes or in `q[…]` (a `\` before the closing quote set aside):
/// the names a script spells, those of fields among them.
fn names(script: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (open, close) in [("\"", '"'), ("q[", ']')] {
        let mut rest = script;
        while let Some(start) = rest.find(open) {
            let after = &rest[start + open.len()..];
            let Some(end) = after.find(close) else {
                break;
            };
            let word = after[..end].trim_end_matches('\\');
            let named = !word.is_empty()
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_');
            if named && !found.iter().any(|known| known == word) {
                found.push(word.to_owned());
            }
            // A double quote that closes one word may open the next (the
            // quotes of the line are escaped ones inside a text).
            rest = if close == '"' {
                &after[end..]
            } else {
                &after[end + 1..]
            };
        }
    }
    found.sort();
    found
}

/// Guards the two `include_str!` of `PERL_SEND` and `PYTHON_SEND` in
/// `remote_hooks.rs`: with either put back to the sender that only hands a
/// line on (`my $l = <STDIN>` / `readline(4097)`), the command of that kind
/// holds no parse, no bound and no field, and this fails.
#[test]
fn the_command_of_either_sender_takes_the_ids_from_a_bounded_parse() {
    let bound = MAX_REPORT_INPUT.to_string();
    let over = (MAX_REPORT_INPUT + 1).to_string();
    assert_eq!(MAX_REPORT_INPUT, 1024 * 1024);
    for (sender, script) in [(perl(), PERL_SEND), (python(), PYTHON_SEND)] {
        for (event, notice) in [
            ("PreToolUse", None),
            ("SessionStart", None),
            ("Notification", Some("permission_prompt")),
        ] {
            let command = hook_command(&sender, event, notice).expect("a command");
            // The whole sender is the last word of the command.
            assert!(command.ends_with(&shell_word(script)), "{command}");
            // The bound on what is read, and the four fields.
            assert!(command.contains(&bound), "{command}");
            for field in FIELDS {
                assert!(command.contains(field), "{field}: {command}");
            }
        }
    }

    // perl: it reads on only while it has at most the bound, parses only
    // what is within it, with the parser of its core.
    let reading = format!(
        "while (length($in) <= {bound}) {{ {} }}",
        "my $got = read(STDIN, $in, 65536, length $in); last unless $got;"
    );
    assert!(PERL_SEND.contains(&reading), "{PERL_SEND}");
    assert!(PERL_SEND.contains(&format!("if (length($in) <= {bound}) {{")));
    assert!(PERL_SEND.contains("my $j = JSON::PP->new->utf8->decode($in);"));
    assert!(PERL_SEND.contains("if (ref($j) eq q[HASH]) {"));
    // python: one byte more than the bound is asked for, so that "too
    // long" is seen, and only what is within the bound is parsed.
    assert!(PYTHON_SEND.contains(&format!("d = sys.stdin.buffer.read({over})")));
    assert!(PYTHON_SEND.contains(&format!("j = loads(d) if len(d) <= {bound} else None")));
    assert!(PYTHON_SEND.contains("if type(j) is dict:"));

    // The forms, exactly: a value of any other form is left out.
    for form in [
        r"[q[tool_use_id], qr/\A[A-Za-z0-9_-]{1,64}\z/]",
        r"[q[agent_id], qr/\A[A-Za-z0-9_-]{1,64}\z/]",
        r"[q[session_id], qr/\A[A-Za-z0-9-]{1,64}\z/]",
        r"[q[source], qr/\A[a-z_]{1,32}\z/]",
        // A number is no id, though it would read like one.
        "and not ref $v and $v =~ $f->[1] and not length($v & q[]);",
        "next if $f->[0] eq q[source] and $e ne q[SessionStart];",
    ] {
        assert!(PERL_SEND.contains(form), "{form}");
    }
    for form in [
        "A = \"abcdefghijklmnopqrstuvwxyz\"",
        "I = A + A.upper() + \"0123456789-\"",
        "(\"tool_use_id\", 64, I + \"_\")",
        "(\"agent_id\", 64, I + \"_\")",
        "(\"session_id\", 64, I)",
        "(\"source\", 32 if e == \"SessionStart\" else 0, A + \"_\")",
        "return type(value) is str and 0 < len(value) <= most and not value.strip(allowed)",
    ] {
        assert!(PYTHON_SEND.contains(form), "{form}");
    }
}

/// Guards the list of fields in `remote_hooks/report.pl` and `report.py`:
/// with one more name of the input added to either (`tool_name`, say, as
/// the recording hook has it), the name is found here. Nothing an agent or
/// the user wrote leaves the host through the reporting hook.
#[test]
fn a_sender_names_the_four_fields_and_nothing_else_of_the_input() {
    for script in [PERL_SEND, PYTHON_SEND] {
        let mut expected: Vec<String> = FIELDS
            .into_iter()
            // The fixed words of the line itself.
            .chain(["v", "mark", "event", "hook_event_name", "notification_type"])
            .map(str::to_owned)
            .collect();
        expected.sort();
        let mut named = names(script);
        // The alphabets of the forms in python are no names.
        named.retain(|name| name != "_" && name != "abcdefghijklmnopqrstuvwxyz");
        assert_eq!(named, expected, "{script}");
        for never in NEVER {
            assert!(!script.contains(never), "{never}");
        }
        // The environment is not read, and nothing is printed.
        for word in [
            "ENV", "environ", "print(", "STDOUT", "STDERR", "stdout", "stderr",
        ] {
            assert!(!script.contains(word), "{word}");
        }
    }
}

/// Guards the first statement and the deadlines of both senders: with the
/// alarm moved behind the modules, with its handler taken out (so that the
/// shell reports a killed child), or with the parse given no deadline of
/// its own (`alarm 1` / `signal.alarm(1)` before the read), this fails.
#[test]
fn the_alarm_is_armed_first_and_the_ids_never_cost_the_line() {
    assert!(PERL_SEND.starts_with("BEGIN { alarm 2 } use IO::Socket::UNIX;\n"));
    assert!(PYTHON_SEND.starts_with("import signal, socket, sys\nsignal.alarm(2)\n"));
    // When it rings the sender ends by itself, with 0 and without a word.
    assert!(PERL_SEND.contains("$SIG{ALRM} = sub { die qq[late\\n] };"));
    assert!(PERL_SEND.ends_with("};\nexit 0;\n"));
    assert!(PYTHON_SEND.contains(concat!(
        "def late(number, frame):\n    sys.exit(0)\n",
        "signal.signal(signal.SIGALRM, late)\n"
    )));
    // One second for the ids, inside something that catches everything;
    // then one second for the socket. In that order.
    let order = |script: &str, steps: &[&str]| {
        let mut from = 0;
        for step in steps {
            let at = script[from..]
                .find(step)
                .unwrap_or_else(|| panic!("{step} is missing or out of its place"));
            from += at + step.len();
        }
    };
    order(
        PERL_SEND,
        &[
            "my $x = q[];",
            "eval { eval {\n    alarm 1;",
            "read(STDIN,",
            "require JSON::PP;",
            "$x = $y;",
            "}; alarm 0; 1; };",
            "eval {\n    alarm 1;",
            "IO::Socket::UNIX->new(Peer => $p)",
            "print {$s} $l;",
        ],
    );
    order(
        PYTHON_SEND,
        &[
            "x = \"\"",
            "try:\n    try:\n        signal.alarm(1)",
            "from json import loads",
            "sys.stdin.buffer.read(",
            "    finally:\n        signal.alarm(0)\nexcept BaseException:\n",
            "    x = \"\"\nsignal.alarm(1)\n",
            "s.connect(p)",
            "s.sendall(l.encode())",
        ],
    );
    // The parser is loaded where the ids are read and nowhere before: a
    // host whose perl or python has none still reports, without ids. (The
    // probe for a sender, `ssh.rs` `HOOK_SENDER`, takes an interpreter
    // with its parser before one without, and one without before none;
    // `ssh_probe_tests` reads only what is loaded at the top.)
    assert!(!PERL_SEND.contains("use JSON::PP"));
    assert!(!PYTHON_SEND.contains("import json"));
    // One word in single quotes for any shell.
    for script in [PERL_SEND, PYTHON_SEND] {
        assert!(!script.contains('\''));
        assert!(!script.contains('!'));
    }
}

/// The words of the line, as the core reads it. Guards the line both
/// senders put together: with a field moved, renamed or written without
/// its quotes in either, the two no longer say the same.
#[test]
fn both_senders_write_the_same_line_of_fixed_words() {
    let perl = concat!(
        r#"my $l = q[{"v":1,"mark":"] . $m . q[","event":{"hook_event_name":"] . $e . q["] . "#,
        r#"(length $n ? q[,"notification_type":"] . $n . q["] : q[]) . $x . qq[}}\n];"#
    );
    assert!(PERL_SEND.contains(perl), "{PERL_SEND}");
    assert!(PERL_SEND.contains(r#"$y .= q[,"] . $f->[0] . q[":"] . $v . q["] if defined $v"#));
    let python = concat!(
        r#"l = "{\"v\":1,\"mark\":\"" + m + "\",\"event\":{\"hook_event_name\":\"" + e + "\"" + "#,
        r#"(",\"notification_type\":\"" + n + "\"" if n else "") + x + "}}\n""#
    );
    assert!(PYTHON_SEND.contains(python), "{PYTHON_SEND}");
    assert!(PYTHON_SEND.contains(r#"x += ",\"" + k + "\":\"" + v + "\"""#));
    // What the shell hands over is checked again before it is written.
    assert!(PERL_SEND.contains(concat!(
        r"exit 0 unless length $p and $m =~ /\A[0-9a-f]{32}\z/ ",
        r"and $e =~ /\A[A-Za-z]{1,32}\z/ and $n =~ /\A[a-z_]{0,32}\z/;"
    )));
    assert!(PYTHON_SEND.contains(concat!(
        "(p and len(m) == 32 and fits(m, 32, \"0123456789abcdef\") ",
        "and fits(e, 32, A + A.upper()) and (n == \"\" or fits(n, 32, A + \"_\"))) ",
        "or sys.exit(0)\n"
    )));
}

struct Form {
    kind: String,
    since: String,
    today: bool,
    script: String,
    tail: String,
}

fn forms() -> Vec<Form> {
    let read: Value = serde_json::from_str(FORMS).expect("the fixture is JSON");
    read["forms"]
        .as_array()
        .expect("a list of forms")
        .iter()
        .map(|form| Form {
            kind: form["kind"].as_str().expect("a kind").to_owned(),
            since: form["since"].as_str().expect("a commit").to_owned(),
            today: form["today"].as_bool().expect("a flag"),
            script: form["script"].as_str().expect("a script").to_owned(),
            tail: form["tail"].as_str().expect("a tail").to_owned(),
        })
        .collect()
}

/// Guards the fixture against lagging behind the code: with `HOOK_SCRIPT`
/// or `RECORD_SHELL` changed and no new entry in
/// `tests/data/host_entry_forms.json` (the old one set to `"today": false`,
/// the new one added), this fails, and the form of before would be in no
/// test.
#[test]
fn the_fixture_of_forms_holds_the_scripts_of_this_build() {
    let forms = forms();
    for (kind, script) in [("report", HOOK_SCRIPT), ("record", RECORD_SHELL)] {
        let today: Vec<&Form> = forms
            .iter()
            .filter(|form| form.kind == kind && form.today)
            .collect();
        assert_eq!(today.len(), 1, "{kind}");
        assert_eq!(today[0].script, script, "{kind}");
        // And it is the last of its kind: forms are added, never moved.
        let last = forms.iter().rev().find(|form| form.kind == kind).unwrap();
        assert_eq!(last.since, today[0].since, "{kind}");
    }
}

/// Guards `mark::is_of(handler, mark::Kind::Report)` in `is_mimirs`: the
/// reporting script of before the ids (fixture, `w-hooks-truth HT-H1`) is in
/// no constant of this build, so with that call taken out its entries are
/// nobody's, a removal leaves them on the host and a setup adds a second
/// entry beside each (every event would arrive twice, once without ids).
#[test]
fn an_entry_of_the_command_before_the_ids_is_mimirs_never_on_and_a_setup_replaces_it() {
    let before: Vec<Form> = forms()
        .into_iter()
        .filter(|form| form.kind == "report" && !form.today)
        .collect();
    // The form this branch replaced is among them.
    assert!(before
        .iter()
        .any(|form| form.since == "w-hooks-truth HT-H1"));
    assert!(before.len() >= 3);
    let name = crate::instance::current().hook_word("mimir-hook");
    let foreign = json!({"type": "command", "command": "notify-send done"});
    for form in &before {
        let since = &form.since;
        assert_ne!(form.script, HOOK_SCRIPT, "{since}");
        let command = format!(
            "/bin/sh -c {} {name} {}",
            shell_word(&form.script),
            form.tail
        );
        let old = json!({"type": "command", "command": command, "timeout": 5});
        assert_eq!(mark::kind_of(&command), Some(mark::Kind::Report), "{since}");
        assert!(is_mimirs(&old), "{since}");
        let hooks = json!({"Stop": [{"hooks": [foreign.clone()]}, {"hooks": [old.clone()]}]});
        // Mimir's, of another version: it does not count as reporting.
        assert!(!is_on(&hooks, None, "Stop", None), "{since}");
        assert!(!is_on(&hooks, Some(&perl()), "Stop", None), "{since}");
        assert_eq!(mark::count(&hooks).other_version, 1, "{since}");

        // "Remove" takes it and leaves the user's own hook.
        let removed = remove_recommended(&hooks);
        assert_eq!(removed, json!({"Stop": [{"hooks": [foreign.clone()]}]}));

        // "Set up" replaces it: one entry of Mimir's for the event, of
        // today's text, with the ids.
        for sender in [perl(), python()] {
            let set_up = add_recommended(&hooks, &sender).expect("hooks that can be edited");
            let groups = set_up["Stop"].as_array().expect("groups");
            let mimirs: Vec<&Value> = groups
                .iter()
                .filter_map(|group| group["hooks"].as_array())
                .flatten()
                .filter(|handler| is_mimirs(handler))
                .collect();
            assert_eq!(mimirs.len(), 1, "{since}");
            let expected = hook_command(&sender, "Stop", None).expect("a command");
            assert_eq!(mimirs[0]["command"], Value::from(expected.clone()));
            assert!(expected.contains("tool_use_id"));
            assert!(is_on(&set_up, Some(&sender), "Stop", None), "{since}");
            assert_eq!(mark::count(&set_up).other_version, 0, "{since}");
            assert_eq!(groups[0], json!({"hooks": [foreign.clone()]}), "{since}");
            // And all of it goes again.
            assert_eq!(
                remove_recommended(&set_up),
                json!({"Stop": [{"hooks": [foreign.clone()]}]})
            );
        }
        // Alone in the file, nothing is left of it.
        let alone = json!({"Stop": [{"hooks": [old]}]});
        assert!(claude_hooks::is_empty(&remove_recommended(&alone)));
    }
}
