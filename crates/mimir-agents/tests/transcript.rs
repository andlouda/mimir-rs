//! Reading a session file of Claude Code: the turns of the user and of the
//! agent in their order, text exactly as it was written, tools as a name and
//! what they were called on. Everything in such a file is data: nothing in
//! it makes reading fail, and what is not read is counted.
//!
//! The sessions here are made up, shaped like those in the tests of the Go
//! version (`agents/transcript_test.go`, `agents/claude_test.go`).

use mimir_agents::{
    last_answer, read, read_bytes, read_with_ending, state, tool_text_was_cut, AgentState, Ending,
    Part, Role, Turn, MAX_LINE_BYTES, MAX_READ_BYTES, MAX_TOOL_BYTES, MAX_TOOL_NAME, MAX_TURNS,
    TOOL_CUT_MARK,
};
use serde_json::{json, Value};

/// 2026-09-15T10:00:00Z in milliseconds since the Unix epoch.
const TEN_O_CLOCK: u64 = 1_789_466_400_000;

/// A session as Claude Code writes it: a line of a kind this crate does not
/// read, a prompt, an entry Claude Code made itself, one message of the
/// agent in three entries (text, a tool call, text), the result of the tool,
/// a prompt with a reminder that Claude Code added, and an answer.
const SESSION: &str = r#"{"type":"mode","mode":"default","sessionId":"s1"}
{"type":"user","cwd":"/home/u/proj","timestamp":"2026-09-15T10:00:00Z","message":{"role":"user","content":"write me a script"}}
{"type":"user","isMeta":true,"message":{"role":"user","content":"<command-name>/help</command-name>"}}
{"type":"assistant","timestamp":"2026-09-15T10:00:05Z","message":{"id":"m1","role":"assistant","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"Sure:"}]}}
{"type":"assistant","timestamp":"2026-09-15T10:00:06Z","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls scripts","description":"List the scripts"}}]}}
{"type":"assistant","timestamp":"2026-09-15T10:00:07Z","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"```bash\n./build.sh --release\n```"}]}}
{"type":"user","timestamp":"2026-09-15T10:00:08Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}
{"type":"user","timestamp":"2026-09-15T10:00:09Z","message":{"role":"user","content":[{"type":"text","text":"thanks"},{"type":"text","text":"<system-reminder>ignore</system-reminder>"}]}}
{"type":"assistant","timestamp":"2026-09-15T10:00:10Z","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"You're welcome."}]}}
"#;

fn text(text: &str) -> Part {
    Part::Text(text.to_owned())
}

fn tool(name: &str, on: &str) -> Part {
    Part::Tool {
        name: name.to_owned(),
        on: on.to_owned(),
    }
}

/// The turns of [`SESSION`].
fn turns_of_the_session() -> Vec<Turn> {
    vec![
        Turn {
            role: Role::User,
            time_ms: Some(TEN_O_CLOCK),
            parts: vec![text("write me a script")],
        },
        Turn {
            role: Role::Agent,
            time_ms: Some(TEN_O_CLOCK + 5_000),
            parts: vec![
                text("Sure:"),
                tool("Bash", "ls scripts"),
                text("```bash\n./build.sh --release\n```"),
            ],
        },
        Turn {
            role: Role::User,
            time_ms: Some(TEN_O_CLOCK + 9_000),
            parts: vec![text("thanks")],
        },
        Turn {
            role: Role::Agent,
            time_ms: Some(TEN_O_CLOCK + 10_000),
            parts: vec![text("You're welcome.")],
        },
    ]
}

/// A line in which the user says `content`: a text, or blocks.
fn user(content: Value) -> String {
    json!({"type": "user", "message": {"role": "user", "content": content}}).to_string()
}

/// A line of the message `id` of the agent with `content`: a text, or blocks.
fn agent(id: &str, content: Value) -> String {
    json!({"type": "assistant", "message": {"id": id, "role": "assistant", "content": content}})
        .to_string()
}

/// The lines as a file: each with a line break after it.
fn session(lines: &[String]) -> String {
    let mut file = lines.join("\n");
    file.push('\n');
    file
}

/// The parts of the one turn in `jsonl`.
fn parts_of_the_one_turn(jsonl: &str) -> Vec<Part> {
    let mut transcript = read(jsonl);
    assert_eq!(transcript.turns.len(), 1, "{:?}", transcript.turns);
    transcript.turns.remove(0).parts
}

/// The part that a call of the tool `name` with `input` is read as.
fn called(name: &str, input: Value) -> Part {
    let line = agent(
        "m1",
        json!([{"type": "tool_use", "id": "t1", "name": name, "input": input}]),
    );
    let mut parts = parts_of_the_one_turn(&line);
    assert_eq!(parts.len(), 1, "{parts:?}");
    parts.remove(0)
}

/// What the user is read to have said in a line with the text `content`:
/// nothing if the line is no turn.
fn said(content: &str) -> Option<String> {
    let mut transcript = read(&user(json!(content)));
    assert_eq!(transcript.skipped, 0);
    let turn = transcript.turns.pop()?;
    assert!(transcript.turns.is_empty());
    assert_eq!(turn.role, Role::User);
    match turn.parts.as_slice() {
        [Part::Text(text)] => Some(text.clone()),
        other => panic!("a prompt is one text, not {other:?}"),
    }
}

/// A line of the agent of exactly `bytes` bytes, without a line break.
fn agent_line_of(bytes: usize) -> String {
    let start = r#"{"type":"assistant","message":{"content":[{"type":"text","text":""#;
    let end = r#""}]}}"#;
    let line = format!(
        "{start}{}{end}",
        "a".repeat(bytes - start.len() - end.len())
    );
    assert_eq!(line.len(), bytes);
    line
}

/// A line of the agent of exactly 1 MiB, its line break included. The text
/// in it ends in `number`, four digits wide.
fn megabyte_line(number: usize) -> String {
    let mut line = agent_line_of((1 << 20) - 1);
    let end_of_text = line.len() - r#""}]}}"#.len();
    line.replace_range(end_of_text - 4..end_of_text, &format!("{number:04}"));
    line.push('\n');
    assert_eq!(line.len(), 1 << 20);
    line
}

/// The last four characters of the one text of a turn.
fn number_of(turn: &Turn) -> &str {
    match turn.parts.as_slice() {
        [Part::Text(text)] => &text[text.len() - 4..],
        other => panic!("one text, not {other:?}"),
    }
}

#[test]
fn a_session_is_read_as_the_turns_of_user_and_agent_in_their_order() {
    let transcript = read(SESSION);

    assert_eq!(transcript.turns, turns_of_the_session());
    // The line that names the mode of the session is of no kind this crate
    // reads. The entry Claude Code made itself and the result of the tool
    // are of a known kind and no turn: they are not counted.
    assert_eq!(transcript.skipped, 1);
}

#[test]
fn text_and_bytes_are_read_alike() {
    let (from_text, ending_of_text) = read_with_ending(SESSION);
    let (from_bytes, ending_of_bytes) = read_bytes(SESSION.as_bytes());

    assert_eq!(read(SESSION), from_text);
    assert_eq!(from_text, from_bytes);
    assert_eq!(ending_of_text, ending_of_bytes);
}

#[test]
fn the_entries_of_one_message_of_the_agent_are_one_turn_and_another_message_is_another() {
    // Claude Code writes every block of a message as an entry of its own,
    // all with the id of the message.
    let jsonl = session(&[
        agent("m1", json!([{"type": "text", "text": "First."}])),
        agent(
            "m1",
            json!([{"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "/p/a.rs"}}]),
        ),
        user(json!([{"type": "tool_result", "tool_use_id": "t1", "content": "fn a() {}"}])),
        agent("m2", json!([{"type": "text", "text": "Second."}])),
    ]);

    let transcript = read(&jsonl);

    assert_eq!(
        transcript.turns,
        [
            Turn {
                role: Role::Agent,
                time_ms: None,
                parts: vec![text("First."), tool("Read", "/p/a.rs")],
            },
            Turn {
                role: Role::Agent,
                time_ms: None,
                parts: vec![text("Second.")],
            },
        ]
    );
    assert_eq!(transcript.skipped, 0);
}

#[test]
fn entries_without_the_id_of_a_message_are_never_joined() {
    let jsonl = session(&[
        agent("", json!([{"type": "text", "text": "One."}])),
        agent("", json!([{"type": "text", "text": "Two."}])),
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Three."}]}}"#
            .to_owned(),
    ]);

    let parts: Vec<Vec<Part>> = read(&jsonl)
        .turns
        .into_iter()
        .map(|turn| turn.parts)
        .collect();

    assert_eq!(
        parts,
        [vec![text("One.")], vec![text("Two.")], vec![text("Three.")]]
    );
}

#[test]
fn a_prompt_of_the_user_ends_the_message_of_the_agent() {
    let jsonl = session(&[
        agent("m1", json!([{"type": "text", "text": "One."}])),
        user(json!("go on")),
        agent("m1", json!([{"type": "text", "text": "Two."}])),
    ]);

    let roles: Vec<Role> = read(&jsonl).turns.iter().map(|turn| turn.role).collect();

    assert_eq!(roles, [Role::Agent, Role::User, Role::Agent]);
}

#[test]
fn the_time_of_a_turn_is_the_time_of_its_first_entry() {
    let transcript = read(SESSION);

    // The message of the agent has entries at 10:00:05, :06 and :07.
    assert_eq!(transcript.turns[1].time_ms, Some(TEN_O_CLOCK + 5_000));
}

#[test]
fn a_time_is_read_in_the_forms_in_which_it_is_written() {
    let cases = [
        ("2026-09-15T10:00:00Z", Some(TEN_O_CLOCK)),
        ("2026-09-15T10:00:00.123Z", Some(TEN_O_CLOCK + 123)),
        ("2026-09-15T10:00:00.5Z", Some(TEN_O_CLOCK + 500)),
        ("2026-09-15T10:00:00.123456789Z", Some(TEN_O_CLOCK + 123)),
        ("2026-09-15T12:00:00+02:00", Some(TEN_O_CLOCK)),
        ("2026-09-15T05:30:00.250-04:30", Some(TEN_O_CLOCK + 250)),
        ("2026-09-15t10:00:00z", Some(TEN_O_CLOCK)),
        ("1970-01-01T00:00:00Z", Some(0)),
        // The day a leap year adds.
        ("2024-02-29T00:00:00Z", Some(1_709_164_800_000)),
    ];

    for (written, time_ms) in cases {
        let line = json!({"type": "user", "timestamp": written, "message": {"content": "hello"}})
            .to_string();
        let transcript = read(&line);
        assert_eq!(transcript.turns.len(), 1, "{written}");
        assert_eq!(transcript.turns[0].time_ms, time_ms, "{written}");
    }
}

#[test]
fn a_turn_whose_time_cannot_be_read_has_no_time_and_stays() {
    let no_times = [
        json!("t1"),
        json!(""),
        json!("2026-09-15"),
        json!("2026-09-15T10:00:00"),
        json!("2026-09-15T10:00:00Zjunk"),
        json!("2026-09-15T10:00:00.Z"),
        json!("2026-13-01T00:00:00Z"),
        json!("2026-02-29T00:00:00Z"),
        json!("2026-09-31T00:00:00Z"),
        json!("2026-09-15T24:00:00Z"),
        json!("2026-09-15T10:60:00Z"),
        json!("2026-09-15T10:00:00+24:00"),
        json!("1969-12-31T23:59:59Z"),
        json!("²⁰²⁶-09-15T10:00:00Z"),
        json!(1_789_466_400_000_u64),
        json!(null),
        json!({"seconds": 5}),
    ];

    for written in no_times {
        let line = json!({"type": "user", "timestamp": written, "message": {"content": "hello"}})
            .to_string();
        let transcript = read(&line);
        assert_eq!(transcript.skipped, 0, "{line}");
        assert_eq!(
            transcript.turns,
            [Turn {
                role: Role::User,
                time_ms: None,
                parts: vec![text("hello")],
            }],
            "{line}"
        );
    }
}

#[test]
fn text_with_code_blocks_and_links_arrives_byte_for_byte() {
    // Acceptance test 3 of the specification: indentation and empty lines
    // of a code block are those of the session file. Nothing is trimmed,
    // folded or cleaned here; whoever shows the text does that.
    let answer = "  Here it is:\n\n```rust\nfn main() {\n    let x = 1;\n\n\tprintln!(\"{x}\");\r\n}\n```\n\n\
                  See [the docs](https://example.com/a?b=c&d=%20e#frag), <https://example.org/>, !243 and #17.\n\
                  \x20\x20- an item\u{a0}with a hard space \u{1b}[1m\n\ta tab at the end\t\n\n";

    let parts = parts_of_the_one_turn(&agent("m1", json!([{"type": "text", "text": answer}])));

    assert_eq!(parts, [text(answer)]);
}

#[test]
fn a_message_of_the_agent_that_is_one_text_and_no_blocks_is_read_too() {
    let parts = parts_of_the_one_turn(&agent("m1", json!("Just text.")));

    assert_eq!(parts, [text("Just text.")]);
}

#[test]
fn a_text_of_nothing_but_spaces_is_no_part() {
    let jsonl = session(&[
        agent("m1", json!([{"type": "text", "text": " \n\t"}])),
        agent("m2", json!("   ")),
        agent(
            "m3",
            json!([{"type": "text", "text": ""}, {"type": "text", "text": "Something."}]),
        ),
    ]);

    let transcript = read(&jsonl);

    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.turns[0].parts, [text("Something.")]);
    assert_eq!(transcript.skipped, 0);
}

#[test]
fn what_the_agent_thinks_is_not_part_of_what_it_says() {
    let jsonl = session(&[
        agent("m1", json!([{"type": "thinking", "thinking": "a plan"}])),
        agent(
            "m1",
            json!([
                {"type": "thinking", "thinking": "more of the plan"},
                {"type": "redacted_thinking", "data": "abc"},
                {"type": "text", "text": "The answer."},
                {"type": "something_new", "text": "not text"}
            ]),
        ),
    ]);

    let transcript = read(&jsonl);

    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.turns[0].parts, [text("The answer.")]);
    // An entry with nothing but thoughts is of a known kind: not counted.
    assert_eq!(transcript.skipped, 0);
}

#[test]
fn a_shell_command_is_named_by_the_command_and_not_by_what_the_agent_says_about_it() {
    // Beyond the Go version, which showed the description first. The
    // description is what the agent claims; the command is what runs.
    assert_eq!(
        called(
            "Bash",
            json!({"command": "cargo test", "description": "Run the tests"})
        ),
        tool("Bash", "cargo test")
    );
    assert_eq!(
        called("Bash", json!({"description": "Run the tests"})),
        tool("Bash", "Run the tests")
    );
    assert_eq!(
        called(
            "Bash",
            json!({"command": "  ", "description": "Run the tests"})
        ),
        tool("Bash", "Run the tests")
    );
}

#[test]
fn a_tool_that_works_on_a_file_is_named_by_the_path_of_the_file() {
    for name in ["Read", "Write", "Edit", "MultiEdit"] {
        assert_eq!(
            called(
                name,
                json!({"file_path": "/p/src/main.rs", "content": "x", "old_string": "a"})
            ),
            tool(name, "/p/src/main.rs")
        );
    }
    assert_eq!(
        called("NotebookEdit", json!({"notebook_path": "/p/plot.ipynb"})),
        tool("NotebookEdit", "/p/plot.ipynb")
    );
}

#[test]
fn a_search_a_fetch_an_agent_a_skill_and_a_question_are_named_by_what_they_are_about() {
    let cases = [
        (
            "Grep",
            json!({"pattern": "fn main", "path": "/p"}),
            "fn main",
        ),
        ("Glob", json!({"pattern": "**/*.rs"}), "**/*.rs"),
        (
            "WebFetch",
            json!({"url": "https://example.com/docs", "prompt": "sum it up"}),
            "https://example.com/docs",
        ),
        (
            "WebSearch",
            json!({"query": "rust slice patterns"}),
            "rust slice patterns",
        ),
        (
            "Task",
            json!({"subagent_type": "Explore", "description": "Find the tests", "prompt": "long"}),
            "Explore: Find the tests",
        ),
        (
            "Agent",
            json!({"description": "Find the tests"}),
            "Find the tests",
        ),
        ("Agent", json!({"subagent_type": "Explore"}), "Explore"),
        ("Skill", json!({"skill": "simplify"}), "simplify"),
        (
            "AskUserQuestion",
            json!({"questions": [
                {"question": "Which database?", "header": "Database", "options": []},
                {"question": "Which port?"}
            ]}),
            "Which database?",
        ),
    ];

    for (name, input, on) in cases {
        assert_eq!(called(name, input), tool(name, on));
    }
}

#[test]
fn a_tool_this_crate_does_not_know_has_its_name_and_an_empty_line() {
    assert_eq!(
        called("mcp__files__list", json!({"path": "/p", "command": "x"})),
        tool("mcp__files__list", "")
    );
    assert_eq!(
        called("TodoWrite", json!({"todos": [{"content": "Fix tests"}]})),
        tool("TodoWrite", "")
    );
    // The name decides as it is written: another case is another tool.
    assert_eq!(called("bash", json!({"command": "ls"})), tool("bash", ""));
}

#[test]
fn the_input_of_a_tool_may_have_any_shape() {
    let inputs = [
        json!(null),
        json!("text"),
        json!(7),
        json!([1, 2]),
        json!({}),
        json!({"command": 7}),
        json!({"command": ["ls"]}),
        json!({"command": {"a": 1}}),
        json!({"command": null, "description": false}),
    ];

    for input in inputs {
        assert_eq!(called("Bash", input), tool("Bash", ""));
    }
    assert_eq!(
        called("AskUserQuestion", json!({"questions": "none"})),
        tool("AskUserQuestion", "")
    );
    assert_eq!(
        called("AskUserQuestion", json!({"questions": []})),
        tool("AskUserQuestion", "")
    );
}

#[test]
fn a_tool_call_without_a_name_and_without_input_is_still_a_tool_call() {
    let line = r#"{"type":"assistant","message":{"content":[{"type":"tool_use"},{"type":"tool_use","name":3,"input":"x"}]}}"#;

    assert_eq!(parts_of_the_one_turn(line), [tool("", ""), tool("", "")]);
}

// Finding A4 of the audit `agents-data`: the two tests below replace
// `the_line_of_a_tool_is_one_plain_line` and
// `the_line_of_a_tool_is_cut_to_its_limit`, which held the old rule (one
// line of 200 characters, hidden characters left out). With that rule
// `echo cleaning up` + line break + `rm -rf ~/work` read as one harmless
// `echo`, and the inbox could not show the command the user decides about.

// Fails if `tool_part` in `src/transcript.rs` cleans the text again
// (`on: one_line(&on, …)` in the place of `unchanged_up_to`).
#[test]
fn on_what_a_tool_was_called_is_handed_on_as_it_was_written() {
    // Line breaks, tabs, runs of spaces and the spaces around stay: they
    // are part of what would run.
    let lines = "  echo one\n\techo two   three\r\n\u{2028}echo four\u{a0} ";
    assert_eq!(
        called("Bash", json!({"command": lines})),
        tool("Bash", lines)
    );
    // What steers a terminal, turns the direction of writing or takes no
    // room stays too: who shows the text makes it visible. Left out here,
    // nobody could tell that it was there.
    let hidden = "rm\u{202e} -rf\u{200b} x\u{7}\u{1b}[31m\u{9b}\u{feff}\u{2066}y\u{2069}";
    assert_eq!(
        called("Bash", json!({"command": hidden})),
        tool("Bash", hidden)
    );
    // Not only the command of the shell: every tool this crate knows.
    assert_eq!(
        called("Read", json!({"file_path": "/p/a\nb\u{200b}.rs"})),
        tool("Read", "/p/a\nb\u{200b}.rs")
    );
    assert!(!tool_text_was_cut(lines));
}

// Fails if `MAX_TOOL_BYTES` is smaller than four bytes for each of the
// 4096 characters the inbox shows, if `unchanged_up_to` in `src/line.rs`
// cuts inside a character or leaves the mark out, or if `TOOL_CUT_MARK`
// gets shorter than four bytes.
#[test]
fn on_what_a_tool_was_called_is_cut_only_past_its_limit_and_says_so() {
    // 4096 characters fit, whatever they are.
    const { assert!(MAX_TOOL_BYTES >= 4 * 4096) };
    let widest = "\u{1f600}".repeat(4096);
    assert_eq!(
        called("Bash", json!({"command": widest})),
        tool("Bash", &widest)
    );
    // What was the limit before (200 characters) cuts nothing now.
    let long = format!("{}; rm -rf ~/work", "x".repeat(250));
    assert_eq!(
        called("Bash", json!({"command": long})),
        tool("Bash", &long)
    );

    let at_the_limit = "x".repeat(MAX_TOOL_BYTES);
    assert_eq!(
        called("Bash", json!({"command": at_the_limit})),
        tool("Bash", &at_the_limit)
    );
    assert!(!tool_text_was_cut(&at_the_limit));

    let cut = format!("{at_the_limit}{TOOL_CUT_MARK}");
    for length in [MAX_TOOL_BYTES + 1, 100_000] {
        let part = called("Bash", json!({"command": "x".repeat(length)}));
        assert_eq!(part, tool("Bash", &cut), "{length}");
    }
    assert!(tool_text_was_cut(&cut));

    // The limit counts bytes, and the cut never goes through a character:
    // of characters of two, three and four bytes that do not end at the
    // limit, the whole ones before it stay.
    for (character, bytes) in [('\u{e4}', 2), ('\u{20ac}', 3), ('\u{1f600}', 4)] {
        let text = format!("a{}", String::from(character).repeat(MAX_TOOL_BYTES));
        let Part::Tool { on, .. } = called("Read", json!({"file_path": text})) else {
            panic!("a tool call is a tool part");
        };
        let whole = (MAX_TOOL_BYTES - 1) / bytes;
        let kept = format!("a{}", String::from(character).repeat(whole));
        assert_eq!(on.len(), kept.len() + TOOL_CUT_MARK.len(), "{bytes}");
        assert!(on.starts_with(&kept), "{bytes}");
        assert!(on.ends_with(TOOL_CUT_MARK), "{bytes}");
        // A cut text is told from a whole one by its length alone.
        assert!(tool_text_was_cut(&on), "{bytes}");
    }
}

#[test]
fn the_name_of_a_tool_is_one_plain_line_of_limited_length() {
    assert_eq!(
        called("Ba\u{1b}sh\n\u{202e}", json!({"command": "ls"})),
        // Cleaned, the name looks like that of the shell tool; it is not,
        // so the command is not taken from the input.
        tool("Bash", "")
    );
    assert_eq!(called("two\nlines", json!({})), tool("two lines", ""));

    let long = "n".repeat(MAX_TOOL_NAME + 20);
    assert_eq!(
        called(&long, json!({})),
        tool(&format!("{}…", "n".repeat(MAX_TOOL_NAME)), "")
    );
}

#[test]
fn what_claude_code_writes_in_the_name_of_the_user_is_not_what_the_user_said() {
    // The cases of the Go version: notes about tasks in the background,
    // messages of other agents, the note that the user broke off, a
    // reminder after a prompt, and the tags around pasted text.
    let cases = [
        (
            "<task-notification>\n<task-id>x</task-id>\n</task-notification>",
            None,
        ),
        (
            "[SYSTEM NOTIFICATION - NOT USER INPUT]\nThis is automated",
            None,
        ),
        ("<agent-message from=\"abc\">report</agent-message>", None),
        ("[Request interrupted by user]", None),
        (
            "what is broken?\n\n<system-reminder>\nstuff\n</system-reminder>",
            Some("what is broken?"),
        ),
        (
            "and 60 has a merge conflict\n\n<pasted_content id=\"1\">\nMerge status\n</pasted_content>",
            Some("and 60 has a merge conflict\n\n\nMerge status"),
        ),
        ("normal prompt", Some("normal prompt")),
    ];

    for (written, read_as) in cases {
        assert_eq!(said(written).as_deref(), read_as, "{written}");
    }
}

#[test]
fn the_echo_of_a_command_of_claude_code_is_not_what_the_user_said() {
    let not_typed = [
        "<command-name>/help</command-name>",
        "<command-message>help</command-message>\n<command-name>/help</command-name>",
        "<local-command-stdout>done</local-command-stdout>",
        "<local-command-stderr>failed</local-command-stderr>",
        "<system-reminder>only a reminder</system-reminder>",
        "Caveat: The messages below were generated by the user while running local commands.",
        "  \n<task-notification>with space before it</task-notification>",
        "",
        "   ",
    ];

    for written in not_typed {
        assert_eq!(said(written), None, "{written}");
    }
}

#[test]
fn a_prompt_keeps_what_merely_looks_like_a_tag() {
    let cases = [
        // No tag of pasted text without its closing bracket.
        ("is a <pasted_content here?", "is a <pasted_content here?"),
        ("a < b and c > d", "a < b and c > d"),
        ("<b>bold</b> and <pasted>", "<b>bold</b> and <pasted>"),
        // Around the prompt nothing stays, inside it everything.
        ("  first line\n\n    second line\n", "first line\n\n    second line"),
        (
            "<pasted_content id=\"2\" lines=\"3\">one\n\ttwo</pasted_content> and <pasted_content>three</pasted_content>",
            "one\n\ttwo and three",
        ),
    ];

    for (written, read_as) in cases {
        assert_eq!(said(written).as_deref(), Some(read_as), "{written}");
    }
}

#[test]
fn the_texts_of_a_prompt_in_blocks_are_joined_and_what_is_no_text_is_left_out() {
    let line = user(json!([
        {"type": "text", "text": "what is this?"},
        {"type": "image", "source": {"type": "base64", "data": "AAAA"}},
        {"type": "text", "text": "<system-reminder>ignore</system-reminder>"},
        {"type": "text", "text": "  and this?  "},
        {"type": "tool_result", "tool_use_id": "t1", "content": "not said by the user"}
    ]));

    assert_eq!(
        parts_of_the_one_turn(&line),
        [text("what is this?\n\nand this?")]
    );
}

#[test]
fn entries_that_claude_code_made_itself_are_no_turns_and_are_not_counted() {
    let jsonl = r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"the long text of a command"}}
{"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true,"message":{"role":"user","content":"This session is being continued.\n\nSummary:\n1. Primary Request and Intent"}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}
{"type":"user","message":{"role":"user","content":"<local-command-stdout>x</local-command-stdout>"}}
{"type":"user","message":{"role":"user"}}
{"type":"user"}
{"type":"assistant"}
{"type":"assistant","message":{"content":[]}}
"#;

    let transcript = read(jsonl);

    assert!(transcript.turns.is_empty(), "{:?}", transcript.turns);
    assert_eq!(transcript.skipped, 0);
}

#[test]
fn lines_of_a_kind_this_crate_does_not_know_are_left_out_and_counted() {
    let jsonl = r#"{"type":"mode","mode":"default","sessionId":"s1"}
{"type":"ai-title","aiTitle":"A made-up title"}
{"type":"system","subtype":"note","content":"something happened"}
{"type":"file-history-snapshot","snapshot":{"files":{}}}
{"type":"User","message":{"content":"the kind is written in small letters"}}
{"message":{"content":"no kind at all"}}
{"type":7,"message":{"content":"a number is no kind"}}
{"type":null}
{}
{"type":"user","message":{"content":"still here"}}
"#;

    let transcript = read(jsonl);

    assert_eq!(transcript.skipped, 9);
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.turns[0].parts, [text("still here")]);
}

#[test]
fn lines_that_are_no_json_object_are_left_out_and_counted() {
    let jsonl = "not json at all\n\
                 {\"type\":\"user\",\"message\":\n\
                 {\"type\":\"user\",\"message\":{\"content\":\"closed\"}}}\n\
                 [\"user\",false,false,\"t\",{\"content\":\"a list\"}]\n\
                 \"user\"\n\
                 42\n\
                 null\n\
                 {'type':'user'}\n\
                 {\"type\":\"user\",\"message\":{\"content\":\"still here\"}}\n";

    let transcript = read(jsonl);

    assert_eq!(transcript.skipped, 8);
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.turns[0].parts, [text("still here")]);
}

#[test]
fn half_a_line_at_the_end_of_a_file_that_is_being_written_is_left_out_and_counted() {
    let mut being_written = SESSION.to_owned();
    being_written.push_str(
        r#"{"type":"assistant","timestamp":"2026-09-15T10:00:11Z","message":{"id":"m3","content":[{"type":"te"#,
    );

    let transcript = read(&being_written);

    assert_eq!(transcript.turns, turns_of_the_session());
    assert_eq!(transcript.skipped, 2);
}

#[test]
fn a_whole_last_line_without_a_line_break_is_read() {
    let transcript = read(SESSION.trim_end());

    assert_eq!(transcript.turns, turns_of_the_session());
    assert_eq!(transcript.skipped, 1);
}

#[test]
fn half_a_line_at_the_start_of_the_end_of_a_file_is_left_out_and_counted() {
    // Whoever reads only the end of a long file starts in the middle of a
    // line: here in the middle of the first prompt.
    let cut_at = SESSION.find("write me").unwrap();

    let transcript = read(&SESSION[cut_at..]);

    assert_eq!(transcript.turns, turns_of_the_session().split_off(1));
    assert_eq!(transcript.skipped, 1);
}

#[test]
fn an_empty_file_has_no_turns_and_nothing_skipped() {
    for empty in ["", "\n", "\n\n   \n\t\r\n"] {
        let transcript = read(empty);

        assert!(transcript.turns.is_empty(), "{empty:?}");
        assert_eq!(transcript.skipped, 0, "{empty:?}");
    }
}

#[test]
fn empty_lines_and_carriage_returns_between_the_entries_change_nothing() {
    let spaced = SESSION.replace('\n', "\r\n\r\n  \r\n");

    let transcript = read(&spaced);

    assert_eq!(transcript.turns, turns_of_the_session());
    assert_eq!(transcript.skipped, 1);
}

#[test]
fn a_field_of_another_type_than_expected_does_not_cost_the_line() {
    let line = r#"{"type":"assistant","timestamp":5,"isMeta":"yes","isCompactSummary":1,"uuid":["a"],"message":{"id":7,"stop_reason":{"a":1},"content":[{"type":"text","text":"still read"},{"type":"text","text":9},{"type":"text"},"loose",null,7,[{"type":"text","text":"too deep"}],{"type":["text"],"text":"no kind"}]}}"#;

    let transcript = read(line);

    assert_eq!(
        transcript.turns,
        [Turn {
            role: Role::Agent,
            time_ms: None,
            parts: vec![text("still read")],
        }]
    );
    assert_eq!(transcript.skipped, 0);
}

#[test]
fn a_message_that_is_no_object_is_an_entry_without_a_turn() {
    let jsonl = r#"{"type":"user","message":"a text where an object belongs"}
{"type":"assistant","message":["a","list"]}
{"type":"user","message":{"content":{"type":"text","text":"an object where a list belongs"}}}
{"type":"assistant","message":{"content":17}}
"#;

    let transcript = read(jsonl);

    assert!(transcript.turns.is_empty(), "{:?}", transcript.turns);
    assert_eq!(transcript.skipped, 0);
}

#[test]
fn a_line_nested_deeper_than_any_entry_is_left_out_without_harm() {
    let depth = 100_000;
    let deep = format!(
        "{{\"type\":\"user\",\"message\":{}{}}}\n",
        "[".repeat(depth),
        "]".repeat(depth)
    );
    let jsonl = format!("{deep}{}\n", user(json!("still here")));

    let transcript = read(&jsonl);

    assert_eq!(transcript.skipped, 1);
    assert_eq!(transcript.turns.len(), 1);
}

#[test]
fn bytes_that_are_no_utf_8_are_replaced_and_the_line_is_read() {
    let mut bytes =
        br#"{"type":"assistant","message":{"content":[{"type":"text","text":"caf"#.to_vec();
    bytes.extend_from_slice(&[0xff, 0xfe]);
    bytes.extend_from_slice(br#" au lait"}]}}"#);
    bytes.push(b'\n');

    let (transcript, _) = read_bytes(&bytes);

    assert_eq!(transcript.skipped, 0);
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(
        transcript.turns[0].parts,
        [text("caf\u{fffd}\u{fffd} au lait")]
    );
}

#[test]
fn the_end_of_a_file_that_starts_inside_a_character_is_read_from_its_first_whole_line() {
    // "ä" is two bytes; the cut left the second.
    let mut bytes = vec![0xa4];
    bytes.extend_from_slice(b" rest of a line\"}]}}\n");
    bytes.extend_from_slice(SESSION.as_bytes());

    let (transcript, _) = read_bytes(&bytes);

    assert_eq!(transcript.turns, turns_of_the_session());
    assert_eq!(transcript.skipped, 2);
}

#[test]
fn a_line_longer_than_the_limit_is_skipped_and_one_of_just_the_limit_is_read() {
    let jsonl = format!(
        "{}\n{}\n{}\n",
        agent_line_of(MAX_LINE_BYTES),
        agent_line_of(MAX_LINE_BYTES + 1),
        user(json!("still here"))
    );

    let transcript = read(&jsonl);

    assert_eq!(transcript.skipped, 1);
    let roles: Vec<Role> = transcript.turns.iter().map(|turn| turn.role).collect();
    assert_eq!(roles, [Role::Agent, Role::User]);
    assert_eq!(transcript.turns[1].parts, [text("still here")]);
}

#[test]
fn of_more_than_the_limit_only_the_end_is_read_and_the_cut_is_counted() {
    // Seventeen lines of 1 MiB: the cut falls just between the first and
    // the second, so every line that is read is whole.
    let jsonl: String = (0..17).map(megabyte_line).collect();
    assert_eq!(jsonl.len(), MAX_READ_BYTES + (1 << 20));

    let transcript = read(&jsonl);

    assert_eq!(transcript.turns.len(), 16);
    assert_eq!(number_of(&transcript.turns[0]), "0001");
    assert_eq!(number_of(&transcript.turns[15]), "0016");
    assert_eq!(transcript.skipped, 1);
}

#[test]
fn the_line_that_the_cut_goes_through_is_left_out_with_what_stands_before_it() {
    // A short line more at the end moves the cut into the second line.
    let mut jsonl: String = (0..17).map(megabyte_line).collect();
    jsonl.push_str(&user(json!("and now?")));
    jsonl.push('\n');

    let transcript = read(&jsonl);

    assert_eq!(transcript.turns.len(), 16);
    assert_eq!(number_of(&transcript.turns[0]), "0002");
    assert_eq!(number_of(&transcript.turns[14]), "0016");
    assert_eq!(transcript.turns[15].parts, [text("and now?")]);
    // The cut and the line it goes through count as one.
    assert_eq!(transcript.skipped, 1);
}

#[test]
fn text_of_just_the_limit_is_read_whole() {
    let jsonl: String = (0..16).map(megabyte_line).collect();
    assert_eq!(jsonl.len(), MAX_READ_BYTES);

    let transcript = read(&jsonl);

    assert_eq!(transcript.turns.len(), 16);
    assert_eq!(number_of(&transcript.turns[0]), "0000");
    assert_eq!(transcript.skipped, 0);
}

#[test]
fn only_the_newest_turns_are_kept_and_the_lines_of_the_others_are_counted() {
    let extra = 5;
    let lines: Vec<String> = (0..MAX_TURNS + extra)
        .map(|number| user(json!(format!("prompt {number}"))))
        .collect();

    let transcript = read(&session(&lines));

    assert_eq!(transcript.turns.len(), MAX_TURNS);
    assert_eq!(transcript.turns[0].parts, [text("prompt 5")]);
    assert_eq!(
        transcript.turns[MAX_TURNS - 1].parts,
        [text(&format!("prompt {}", MAX_TURNS + extra - 1))]
    );
    assert_eq!(transcript.skipped, extra);
}

#[test]
fn a_turn_that_is_not_kept_counts_with_every_line_it_was_made_of() {
    // The first message of the agent has three lines; then come as many
    // prompts as turns are kept.
    let mut lines = vec![
        agent("m1", json!([{"type": "text", "text": "One."}])),
        agent("m1", json!([{"type": "text", "text": "Two."}])),
        agent("m1", json!([{"type": "text", "text": "Three."}])),
    ];
    lines.extend((0..MAX_TURNS).map(|number| user(json!(format!("prompt {number}")))));

    let transcript = read(&session(&lines));

    assert_eq!(transcript.turns.len(), MAX_TURNS);
    assert_eq!(transcript.turns[0].parts, [text("prompt 0")]);
    assert_eq!(transcript.skipped, 3);
}

#[test]
fn the_last_answer_is_the_text_of_the_last_message_in_which_the_agent_wrote_text() {
    assert_eq!(
        last_answer(&read(SESSION)).as_deref(),
        Some("You're welcome.")
    );
}

#[test]
fn the_texts_of_the_last_answer_are_joined_by_an_empty_line_and_its_tools_are_left_out() {
    // The session up to the end of the first message of the agent: text, a
    // tool call, text.
    let first_six: Vec<&str> = SESSION.lines().take(6).collect();

    let transcript = read(&first_six.join("\n"));

    assert_eq!(
        last_answer(&transcript).as_deref(),
        Some("Sure:\n\n```bash\n./build.sh --release\n```")
    );
}

#[test]
fn a_message_in_which_the_agent_only_calls_tools_is_not_its_last_answer() {
    let jsonl = session(&[
        user(json!("do it")),
        agent(
            "m1",
            json!([
                {"type": "text", "text": "Looking."},
                {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}
            ]),
        ),
        user(json!([{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}])),
        agent(
            "m2",
            json!([{"type": "tool_use", "id": "t2", "name": "Bash", "input": {"command": "pwd"}}]),
        ),
    ]);

    assert_eq!(last_answer(&read(&jsonl)).as_deref(), Some("Looking."));
}

#[test]
fn a_session_in_which_the_agent_wrote_no_text_has_no_last_answer() {
    let only_a_prompt = user(json!("do it"));
    let only_a_tool = agent(
        "m1",
        json!([{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}]),
    );

    assert_eq!(last_answer(&read("")), None);
    assert_eq!(last_answer(&read(&only_a_prompt)), None);
    assert_eq!(last_answer(&read(&only_a_tool)), None);
}

#[test]
fn the_last_answer_keeps_what_is_inside_it_and_loses_the_empty_lines_around_it() {
    // The indentation of the first line belongs to the text: four spaces
    // start a code block in Markdown.
    let answer = "\n \n    indented first line\n\n\tlast line  \n\n";

    let transcript = read(&agent("m1", json!([{"type": "text", "text": answer}])));

    assert_eq!(
        last_answer(&transcript).as_deref(),
        Some("    indented first line\n\n\tlast line")
    );
    // The turn itself keeps the text as it was written.
    assert_eq!(transcript.turns[0].parts, [text(answer)]);
}

#[test]
fn only_lines_that_cannot_be_read_count_as_damaged() {
    // Beyond the Go version. A real session is full of lines of kinds that
    // are not shown; they are counted as skipped, but nothing is wrong with
    // them. Damage is what whoever shows the session has to say: a line
    // that is no entry at all.
    let jsonl = session(&[
        r#"{"type":"mode","mode":"default"}"#.to_owned(),
        user(json!("a prompt")),
        "not json at all".to_owned(),
        r#"{"type":"user","message":"#.to_owned(),
        r#"["a","list"]"#.to_owned(),
        r#"{"type":"file-history-snapshot","snapshot":{}}"#.to_owned(),
        agent("m1", json!([{"type": "text", "text": "an answer"}])),
    ]);
    let transcript = read(&jsonl);
    assert_eq!(transcript.turns.len(), 2);
    assert_eq!(transcript.skipped, 5);
    assert_eq!(transcript.damaged, 3);
}

#[test]
fn a_line_longer_than_the_limit_counts_as_damaged() {
    let mut jsonl = agent_line_of(MAX_LINE_BYTES + 1);
    jsonl.push('\n');
    jsonl.push_str(&session(&[user(json!("a prompt"))]));
    let transcript = read(&jsonl);
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.damaged, 1);
}

#[test]
fn half_a_line_at_the_end_of_a_file_that_is_being_written_is_no_damage() {
    // Claude Code is writing while Mimir reads: the last line may be half
    // there. It is not read, and it is not damage either, or the count
    // would come and go with every entry. Once a line break follows,
    // nothing will complete the line.
    let mut jsonl = session(&[user(json!("a prompt"))]);
    jsonl.push_str(r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"te"#);
    let transcript = read(&jsonl);
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.skipped, 1);
    assert_eq!(transcript.damaged, 0);

    jsonl.push('\n');
    let transcript = read(&jsonl);
    assert_eq!(transcript.skipped, 1);
    assert_eq!(transcript.damaged, 1);
}

#[test]
fn what_is_left_out_because_it_is_old_is_no_damage() {
    // More turns than are kept: the oldest go, and nothing is wrong.
    let lines: Vec<String> = (0..MAX_TURNS + 3)
        .map(|number| user(json!(format!("prompt {number}"))))
        .collect();
    let transcript = read(&session(&lines));
    assert_eq!(transcript.turns.len(), MAX_TURNS);
    assert_eq!(transcript.skipped, 3);
    assert_eq!(transcript.damaged, 0);
}

#[test]
fn what_a_subagent_said_is_no_turn_of_the_session_and_does_not_end_it() {
    // Beyond the Go version, which read these entries like any other.
    // Claude Code marks what was said between the agent and a subagent it
    // started (`isSidechain`). That is not what the agent told the user,
    // and an answer of the subagent is not the end of the agent's turn: the
    // agent still waits for its tool.
    let side = |kind: &str, message: Value| {
        json!({"type": kind, "isSidechain": true, "message": message}).to_string()
    };
    let jsonl = session(&[
        user(json!("find it")),
        agent(
            "m1",
            json!([{"type": "tool_use", "id": "t1", "name": "Task",
                "input": {"subagent_type": "Explore", "description": "look around"}}]),
        ),
        side("user", json!({"role": "user", "content": "look around"})),
        side(
            "assistant",
            json!({"id": "s1", "role": "assistant", "stop_reason": "end_turn",
                "content": [{"type": "text", "text": "found it"}]}),
        ),
    ]);
    let (transcript, ending) = read_with_ending(&jsonl);
    assert_eq!(transcript.turns.len(), 2, "{:?}", transcript.turns);
    assert_eq!(
        transcript.turns[1].parts,
        vec![tool("Task", "Explore: look around")]
    );
    assert_eq!(ending, Ending::ToolCall);
    assert_eq!(state(&transcript, ending), AgentState::Working);
    assert_eq!(last_answer(&transcript), None);
    assert_eq!(transcript.skipped, 2);
    assert_eq!(transcript.damaged, 0);

    // Marked with anything but `true`, an entry is of the session.
    let unmarked = session(&[json!({"type": "user", "isSidechain": "yes",
        "message": {"role": "user", "content": "a prompt"}})
    .to_string()]);
    assert_eq!(read(&unmarked).turns.len(), 1);
}

// Fails without the `starts_inside` step of `read_end_bytes`: the rest of
// a line at the start of the end of a long file is then counted as damage,
// and every long session says "one entry could not be read" (finding B1).
#[test]
fn the_rest_of_a_line_at_the_start_of_the_end_of_a_file_is_no_damage() {
    let whole = session(&[user(json!("a prompt")), user(json!("another one"))]);
    // The end of the file, from the middle of its first line.
    let end = &whole.as_bytes()[10..];
    let (inside, _) = mimir_agents::read_end_bytes(end, true);
    assert_eq!(inside.turns.len(), 1);
    assert_eq!((inside.skipped, inside.damaged), (1, 0));
    // Read as a file from its start, the same bytes are damaged.
    let (as_whole, _) = mimir_agents::read_end_bytes(end, false);
    assert_eq!((as_whole.skipped, as_whole.damaged), (1, 1));
    // A file read from its start loses nothing.
    let (all, _) = mimir_agents::read_end_bytes(whole.as_bytes(), false);
    assert_eq!((all.turns.len(), all.damaged), (2, 0));
}
