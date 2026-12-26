//! What an agent is doing, told from the end of its session file. The rules
//! are those of the Go version (`agents/state.go`, with the cases of
//! `agents/state_test.go`); the two rules that go beyond it say so.
//!
//! What the Go version called idle is `Done` here: the agent ended its turn.
//! `Waiting` is for an agent that cannot go on without the user. A session
//! file shows that only when the agent called a tool that asks the user;
//! that an agent waits for a permission is known through its hook alone.

use mimir_agents::{
    last_answer, read_with_ending, running_call, state, AgentState, Ending, Part, Role,
    RunningCall, Transcript, Turn, MAX_RUNNING_NAME, TOOLS_THAT_ASK,
};

const PROMPT: &str = r#"{"type":"user","timestamp":"2026-10-07T10:00:00Z","message":{"role":"user","content":"do it"}}"#;
/// The agent says what it does and calls a tool, in one entry.
const TOOL: &str = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","content":[{"type":"text","text":"Looking."},{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}]}}"#;
const RESULT: &str = r#"{"type":"user","timestamp":"2026-10-07T10:00:06Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"x","content":"ok"}]}}"#;
const ANSWER: &str = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:09Z","message":{"id":"m2","content":[{"type":"text","text":"Done. Shall I commit?"}]}}"#;
/// An entry Claude Code made itself.
const META: &str = r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"<local-command-stdout>x</local-command-stdout>"}}"#;
/// The agent asks the user a question through its tool for that.
const QUESTION: &str = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"q","name":"AskUserQuestion","input":{"questions":[{"question":"Which database?"}]}}]}}"#;
const ANSWER_TO_THE_QUESTION: &str = r#"{"type":"user","timestamp":"2026-10-07T10:00:30Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"q","content":"The small one."}]}}"#;

/// What the end of a file with these lines says, how it ends, and the last
/// answer in it.
fn told_by(lines: &[&str]) -> (AgentState, Ending, Option<String>) {
    let (transcript, ending) = read_with_ending(&lines.join("\n"));
    (state(&transcript, ending), ending, last_answer(&transcript))
}

fn state_of(lines: &[&str]) -> AgentState {
    told_by(lines).0
}

/// An entry of `kind` with one block and the reason for which the message
/// stopped, as newer versions of Claude Code write it into every entry.
fn entry(kind: &str, stop_reason: &str, block: &str) -> String {
    format!(
        r#"{{"type":"{kind}","timestamp":"2026-10-07T10:51:36Z","message":{{"role":"{kind}","stop_reason":"{stop_reason}","content":[{block}]}}}}"#
    )
}

const TEXT: &str = r#"{"type":"text","text":"I read the places."}"#;
const THINKING: &str = r#"{"type":"thinking","thinking":"..."}"#;

/// A transcript that ends in a turn of the agent with these tools.
fn agent_called(tools: &[&str]) -> Transcript {
    Transcript {
        turns: vec![Turn {
            role: Role::Agent,
            time_ms: None,
            parts: tools
                .iter()
                .map(|name| Part::Tool {
                    name: (*name).to_owned(),
                    on: String::new(),
                })
                .collect(),
        }],
        skipped: 0,
        damaged: 0,
        last_open_call: None,
        open_subagents: 0,
    }
}

#[test]
fn after_a_prompt_the_agent_is_working() {
    assert_eq!(
        told_by(&[PROMPT]),
        (AgentState::Working, Ending::ForAgent, None)
    );
}

#[test]
fn while_a_tool_runs_the_agent_is_working() {
    assert_eq!(
        told_by(&[PROMPT, TOOL]),
        (
            AgentState::Working,
            Ending::ToolCall,
            Some("Looking.".to_owned())
        )
    );
}

#[test]
fn after_the_result_of_a_tool_the_agent_is_working() {
    // The model has the result and thinks; nothing new is in the file yet.
    assert_eq!(
        told_by(&[PROMPT, TOOL, RESULT]),
        (
            AgentState::Working,
            Ending::ForAgent,
            Some("Looking.".to_owned())
        )
    );
}

#[test]
fn after_its_answer_the_agent_is_done() {
    assert_eq!(
        told_by(&[PROMPT, TOOL, RESULT, ANSWER]),
        (
            AgentState::Done,
            // `ANSWER` names no reason for stopping (finding A6).
            Ending::Unclosed,
            Some("Done. Shall I commit?".to_owned())
        )
    );
}

#[test]
fn an_entry_that_claude_code_made_itself_does_not_change_the_state() {
    assert_eq!(
        told_by(&[PROMPT, ANSWER, META]),
        (
            AgentState::Done,
            Ending::Unclosed,
            Some("Done. Shall I commit?".to_owned())
        )
    );
    assert_eq!(state_of(&[PROMPT, META]), AgentState::Working);
    assert_eq!(state_of(&[META]), AgentState::Unknown);
}

#[test]
fn an_empty_file_tells_nothing() {
    assert_eq!(told_by(&[]), (AgentState::Unknown, Ending::Nothing, None));
}

#[test]
fn lines_of_other_kinds_and_lines_that_cannot_be_read_tell_nothing() {
    let other = r#"{"type":"system","subtype":"note","content":"something happened"}"#;
    let broken = r#"{"type":"assistant","message":{"content":[{"type":"te"#;

    assert_eq!(state_of(&[other, broken]), AgentState::Unknown);
    assert_eq!(state_of(&[PROMPT, ANSWER, other, broken]), AgentState::Done);
    assert_eq!(state_of(&[PROMPT, other, broken]), AgentState::Working);
}

#[test]
fn text_before_a_tool_call_does_not_end_the_turn() {
    // Claude Code writes a message as several entries, text or thoughts
    // first and the tool call after them, each with the reason for which
    // the whole message stopped. Read as an answer, the text made the Go
    // version say "done" for a moment in the middle of a turn.
    let text_first = entry("assistant", "tool_use", TEXT);

    assert_eq!(
        told_by(&[PROMPT, text_first.as_str()]),
        (
            AgentState::Working,
            Ending::ToolAnnounced,
            Some("I read the places.".to_owned())
        )
    );
}

#[test]
fn thoughts_before_a_tool_call_do_not_end_the_turn() {
    let thoughts_first = entry("assistant", "tool_use", THINKING);

    assert_eq!(
        told_by(&[PROMPT, thoughts_first.as_str()]),
        (AgentState::Working, Ending::ToolAnnounced, None)
    );
}

#[test]
fn the_text_that_closes_a_message_ends_the_turn() {
    for stop_reason in ["end_turn", "stop_sequence", "max_tokens"] {
        let closing = entry("assistant", stop_reason, TEXT);

        assert_eq!(
            told_by(&[PROMPT, closing.as_str()]),
            (
                AgentState::Done,
                Ending::Answer,
                Some("I read the places.".to_owned())
            ),
            "{stop_reason}"
        );
    }
}

#[test]
fn text_without_a_reason_for_stopping_ends_the_turn_as_in_older_files() {
    let empty_reason = entry("assistant", "", TEXT);
    let no_reason = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"I read the places."}]}}"#;
    let null_reason = r#"{"type":"assistant","message":{"stop_reason":null,"content":[{"type":"text","text":"I read the places."}]}}"#;

    assert_eq!(state_of(&[PROMPT, empty_reason.as_str()]), AgentState::Done);
    assert_eq!(state_of(&[PROMPT, no_reason]), AgentState::Done);
    assert_eq!(state_of(&[PROMPT, null_reason]), AgentState::Done);
}

#[test]
fn an_entry_of_the_agent_without_a_tool_and_without_a_reason_ends_the_turn_whatever_is_in_it() {
    // The reading of the Go version for older files, which name no reason:
    // any entry of the agent that calls no tool closes the turn, also one
    // with thoughts alone.
    let thoughts =
        r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"..."}]}}"#;
    let nothing_in_it = r#"{"type":"assistant","message":{"content":[]}}"#;

    assert_eq!(state_of(&[PROMPT, thoughts]), AgentState::Done);
    assert_eq!(state_of(&[PROMPT, nothing_in_it]), AgentState::Done);
}

#[test]
fn an_entry_of_the_agent_that_holds_nothing_at_all_does_not_change_the_state() {
    let no_message = r#"{"type":"assistant"}"#;
    let no_content = r#"{"type":"assistant","message":{"id":"m9"}}"#;
    let null_content = r#"{"type":"assistant","message":{"content":null}}"#;

    assert_eq!(
        state_of(&[PROMPT, no_message, no_content, null_content]),
        AgentState::Working
    );
    assert_eq!(
        state_of(&[PROMPT, ANSWER, no_message, no_content, null_content]),
        AgentState::Done
    );
}

#[test]
fn a_tool_call_keeps_the_agent_working_whatever_reason_the_entry_names() {
    let call = r#"{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}"#;

    for stop_reason in ["tool_use", "end_turn", ""] {
        let with_call = entry("assistant", stop_reason, call);
        assert_eq!(
            state_of(&[PROMPT, with_call.as_str()]),
            AgentState::Working,
            "{stop_reason}"
        );
    }
}

#[test]
fn a_note_that_claude_code_writes_in_the_name_of_the_user_sets_the_agent_to_work() {
    // The rule of the Go version: every entry of the user that Claude Code
    // did not mark as its own gives the agent the word, also one that is no
    // turn here.
    let notification = r#"{"type":"user","message":{"role":"user","content":"<task-notification>\n<task-id>x</task-id>\n</task-notification>"}}"#;
    let summary = r#"{"type":"user","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued."}}"#;

    assert_eq!(
        told_by(&[PROMPT, ANSWER, notification]),
        (
            AgentState::Working,
            Ending::ForAgent,
            Some("Done. Shall I commit?".to_owned())
        )
    );
    assert_eq!(state_of(&[PROMPT, ANSWER, summary]), AgentState::Working);
}

#[test]
fn an_agent_that_asks_the_user_through_its_tool_is_waiting() {
    // Beyond the Go version, which knew a waiting agent through its hook
    // alone. A tool that does nothing but ask the user has no result
    // before the user answers.
    assert_eq!(
        told_by(&[PROMPT, QUESTION]),
        (AgentState::Waiting, Ending::ToolCall, None)
    );
}

#[test]
fn an_agent_that_shows_its_plan_for_approval_is_waiting() {
    let plan = r##"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Here is the plan."},{"type":"tool_use","id":"p","name":"ExitPlanMode","input":{"plan":"# Plan\n1. Fix it"}}]}}"##;

    assert_eq!(state_of(&[PROMPT, plan]), AgentState::Waiting);
}

#[test]
fn after_the_answer_of_the_user_the_agent_is_working_again() {
    assert_eq!(
        told_by(&[PROMPT, QUESTION, ANSWER_TO_THE_QUESTION]),
        (AgentState::Working, Ending::ForAgent, None)
    );
}

#[test]
fn a_question_among_other_tool_calls_of_the_same_message_keeps_the_agent_waiting() {
    // The calls of one message are entries of their own with the same id.
    let other_call = r#"{"type":"assistant","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}]}}"#;

    assert_eq!(
        state_of(&[PROMPT, QUESTION, other_call]),
        AgentState::Waiting
    );
}

#[test]
fn an_answered_question_does_not_make_the_next_message_wait() {
    // The next message starts with thoughts and names a tool call that is
    // not in the file yet: the question before it is answered, so the
    // agent is working and nobody is told that it waits.
    let thoughts_first = entry("assistant", "tool_use", THINKING);
    let next_call = r#"{"type":"assistant","message":{"id":"m2","stop_reason":"tool_use","content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}]}}"#;

    assert_eq!(
        state_of(&[
            PROMPT,
            QUESTION,
            ANSWER_TO_THE_QUESTION,
            thoughts_first.as_str()
        ]),
        AgentState::Working
    );
    assert_eq!(
        state_of(&[
            PROMPT,
            QUESTION,
            ANSWER_TO_THE_QUESTION,
            thoughts_first.as_str(),
            next_call
        ]),
        AgentState::Working
    );
}

#[test]
fn a_turn_that_the_user_broke_off_is_done() {
    // Beyond the Go version, in which the note that Claude Code writes
    // counted as an entry of the user and left the agent "working" until
    // the next prompt.
    let broken_off = r#"{"type":"user","timestamp":"2026-10-07T10:00:07Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#;
    let broken_off_as_text =
        r#"{"type":"user","message":{"role":"user","content":"[Request interrupted by user]"}}"#;

    assert_eq!(
        told_by(&[PROMPT, TOOL, broken_off]),
        (
            AgentState::Done,
            Ending::BrokenOff,
            Some("Looking.".to_owned())
        )
    );
    assert_eq!(state_of(&[PROMPT, broken_off_as_text]), AgentState::Done);
    assert_eq!(
        state_of(&[PROMPT, TOOL, broken_off, PROMPT]),
        AgentState::Working
    );
}

#[test]
fn every_way_a_file_can_end_has_its_state() {
    let nothing = Transcript::default();
    let bash = agent_called(&["Bash"]);

    assert_eq!(state(&nothing, Ending::Nothing), AgentState::Unknown);
    assert_eq!(state(&bash, Ending::ForAgent), AgentState::Working);
    assert_eq!(state(&bash, Ending::ToolAnnounced), AgentState::Working);
    assert_eq!(state(&bash, Ending::ToolCall), AgentState::Working);
    assert_eq!(state(&bash, Ending::Answer), AgentState::Done);
    assert_eq!(state(&bash, Ending::BrokenOff), AgentState::Done);
}

#[test]
fn only_an_open_call_of_a_tool_that_asks_the_user_is_waiting() {
    for name in TOOLS_THAT_ASK {
        let asked = agent_called(&["Read", name]);

        assert_eq!(
            state(&asked, Ending::ToolCall),
            AgentState::Waiting,
            "{name}"
        );
        // The call has its result, the next one is named, the turn is over
        // or broken off: nobody waits.
        assert_eq!(
            state(&asked, Ending::ForAgent),
            AgentState::Working,
            "{name}"
        );
        assert_eq!(
            state(&asked, Ending::ToolAnnounced),
            AgentState::Working,
            "{name}"
        );
        assert_eq!(state(&asked, Ending::Answer), AgentState::Done, "{name}");
        assert_eq!(state(&asked, Ending::BrokenOff), AgentState::Done, "{name}");
    }

    // The name of the tool as it is written, and nothing that looks like it.
    for name in [
        "askuserquestion",
        "AskUserQuestion2",
        "mcp__x__AskUserQuestion",
        "",
    ] {
        assert_eq!(
            state(&agent_called(&[name]), Ending::ToolCall),
            AgentState::Working,
            "{name}"
        );
    }
}

#[test]
fn a_question_in_a_turn_before_the_last_one_keeps_nobody_waiting() {
    let mut transcript = agent_called(&["AskUserQuestion"]);
    transcript.turns.push(Turn {
        role: Role::Agent,
        time_ms: None,
        parts: vec![Part::Tool {
            name: "Bash".to_owned(),
            on: "ls".to_owned(),
        }],
    });

    assert_eq!(state(&transcript, Ending::ToolCall), AgentState::Working);
}

// The tool call that runs: the newest call of the agent without its result,
// while the agent works. Its name only, and when it was called.

/// When [`TOOL`] and [`QUESTION`] were written.
const AT_TOOL: u64 = 1_791_367_205_000;
/// Two seconds later.
const TWO_LATER: u64 = 1_791_367_207_000;

/// The tool call that runs, as the end of a file with these lines tells.
fn running_of(lines: &[&str]) -> Option<RunningCall> {
    let (transcript, ending) = read_with_ending(&lines.join("\n"));
    running_call(&transcript, ending)
}

fn runs(name: &str, since_ms: Option<u64>) -> Option<RunningCall> {
    Some(RunningCall {
        name: name.to_owned(),
        since_ms,
    })
}

/// An entry of the agent that calls one tool, with the name as JSON.
fn call_named(name_json: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{{"id":"m1","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"x","name":{name_json},"input":{{}}}}]}}}}"#
    )
}

#[test]
fn one_call_without_its_result_is_the_one_that_runs() {
    assert_eq!(state_of(&[PROMPT, TOOL]), AgentState::Working);
    assert_eq!(running_of(&[PROMPT, TOOL]), runs("Bash", Some(AT_TOOL)));
}

#[test]
fn a_call_with_its_result_runs_no_more() {
    // The agent works on: the model thinks about the result.
    assert_eq!(state_of(&[PROMPT, TOOL, RESULT]), AgentState::Working);
    assert_eq!(running_of(&[PROMPT, TOOL, RESULT]), None);
    // A prompt alone: the agent works, and no tool runs.
    assert_eq!(running_of(&[PROMPT]), None);
}

#[test]
fn of_two_open_calls_the_newest_runs_until_it_has_its_result() {
    // Calls of one message, each an entry of its own with the same id.
    let read = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"r","name":"Read","input":{"file_path":"/a"}}]}}"#;
    let grep = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:07Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"g","name":"Grep","input":{"pattern":"x"}}]}}"#;
    let read_done = r#"{"type":"user","timestamp":"2026-10-07T10:00:08Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"r","content":"a"}]}}"#;
    let grep_done = r#"{"type":"user","timestamp":"2026-10-07T10:00:08Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"g","content":"x"}]}}"#;

    assert_eq!(
        running_of(&[PROMPT, read, grep]),
        runs("Grep", Some(TWO_LATER))
    );
    // The newest has its result: the older one still runs.
    assert_eq!(
        running_of(&[PROMPT, read, grep, grep_done]),
        runs("Read", Some(AT_TOOL))
    );
    assert_eq!(
        running_of(&[PROMPT, read, grep, read_done]),
        runs("Grep", Some(TWO_LATER))
    );
    assert_eq!(
        running_of(&[PROMPT, read, grep, read_done, grep_done]),
        None
    );

    // Two calls in one entry: the second is the newer.
    let both = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"r","name":"Read","input":{}},{"type":"tool_use","id":"g","name":"Grep","input":{}}]}}"#;
    assert_eq!(running_of(&[PROMPT, both]), runs("Grep", Some(AT_TOOL)));
    assert_eq!(
        running_of(&[PROMPT, both, grep_done]),
        runs("Read", Some(AT_TOOL))
    );
}

#[test]
fn an_agent_that_waits_or_is_done_runs_no_tool() {
    // It asks the user: its call has no result, and it is no tool that runs.
    assert_eq!(state_of(&[PROMPT, QUESTION]), AgentState::Waiting);
    assert_eq!(running_of(&[PROMPT, QUESTION]), None);
    let other_call = r#"{"type":"assistant","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}]}}"#;
    assert_eq!(
        state_of(&[PROMPT, QUESTION, other_call]),
        AgentState::Waiting
    );
    assert_eq!(running_of(&[PROMPT, QUESTION, other_call]), None);

    // It is done.
    assert_eq!(running_of(&[PROMPT, TOOL, RESULT, ANSWER]), None);

    // The user broke the turn off while the tool ran, and the next prompt
    // does not bring the call back.
    let broken_off = r#"{"type":"user","timestamp":"2026-10-07T10:00:07Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#;
    assert_eq!(running_of(&[PROMPT, TOOL, broken_off]), None);
    assert_eq!(
        state_of(&[PROMPT, TOOL, broken_off, PROMPT]),
        AgentState::Working
    );
    assert_eq!(running_of(&[PROMPT, TOOL, broken_off, PROMPT]), None);

    // A call left open before a closing answer does not run again when a
    // note of Claude Code gives the agent the word.
    let notification = r#"{"type":"user","message":{"role":"user","content":"<task-notification>\n<task-id>x</task-id>\n</task-notification>"}}"#;
    assert_eq!(
        state_of(&[PROMPT, TOOL, ANSWER, notification]),
        AgentState::Working
    );
    assert_eq!(running_of(&[PROMPT, TOOL, ANSWER, notification]), None);
}

#[test]
fn a_call_without_a_readable_time_has_its_name_and_no_start() {
    let no_time = r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"x","name":"Edit","input":{"file_path":"/a"}}]}}"#;
    let not_a_time = r#"{"type":"assistant","timestamp":"yesterday","message":{"id":"m1","content":[{"type":"tool_use","id":"x","name":"Edit","input":{}}]}}"#;
    let a_number = r#"{"type":"assistant","timestamp":1791367205,"message":{"id":"m1","content":[{"type":"tool_use","id":"x","name":"Edit","input":{}}]}}"#;
    let no_such_day = r#"{"type":"assistant","timestamp":"2026-02-30T10:00:05Z","message":{"id":"m1","content":[{"type":"tool_use","id":"x","name":"Edit","input":{}}]}}"#;

    for line in [no_time, not_a_time, a_number, no_such_day] {
        assert_eq!(running_of(&[PROMPT, line]), runs("Edit", None), "{line}");
    }
}

#[test]
fn a_name_that_is_not_plain_stays_out() {
    let longest = "x".repeat(MAX_RUNNING_NAME);
    for plain in [
        "Bash",
        "mcp__server__tool",
        "web-fetch.v2",
        longest.as_str(),
    ] {
        let line = call_named(&serde_json::to_string(plain).unwrap());
        assert_eq!(
            running_of(&[PROMPT, line.as_str()]),
            runs(plain, Some(AT_TOOL)),
            "{plain}"
        );
    }

    let too_long = "x".repeat(MAX_RUNNING_NAME + 1);
    for unclean in [
        "Ba\u{1b}[31msh",
        "Bash\u{200B}",
        "\u{202E}hsaB",
        "Ba sh",
        "Bash\n",
        "\u{0412}ash",
        "",
        too_long.as_str(),
    ] {
        let line = call_named(&serde_json::to_string(unclean).unwrap());
        // The agent works all the same; nothing of the call is shown.
        assert_eq!(
            state_of(&[PROMPT, line.as_str()]),
            AgentState::Working,
            "{unclean:?}"
        );
        assert_eq!(running_of(&[PROMPT, line.as_str()]), None, "{unclean:?}");
    }
    for not_text in ["42", "null", "[\"Bash\"]", "{\"name\":\"Bash\"}"] {
        let line = call_named(not_text);
        assert_eq!(running_of(&[PROMPT, line.as_str()]), None, "{not_text}");
    }
}

#[test]
fn a_call_that_cannot_be_matched_to_a_result_does_not_run() {
    // Without an id no result can ever close it: it would run for ever.
    let without_id = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","content":[{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#;
    assert_eq!(state_of(&[PROMPT, without_id]), AgentState::Working);
    assert_eq!(running_of(&[PROMPT, without_id]), None);
}

#[test]
fn what_a_subagent_calls_is_not_what_the_agent_runs() {
    // The agent started a subagent; the subagent calls its own tools, and
    // the agent waits for its call all the while.
    let task = r#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t","name":"Task","input":{"description":"look"}}]}}"#;
    let inside = r#"{"type":"assistant","isSidechain":true,"timestamp":"2026-10-07T10:00:07Z","message":{"id":"s1","content":[{"type":"tool_use","id":"s","name":"Read","input":{}}]}}"#;
    let inside_done = r#"{"type":"user","isSidechain":true,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"x"}]}}"#;

    assert_eq!(
        running_of(&[PROMPT, task, inside, inside_done]),
        runs("Task", Some(AT_TOOL))
    );
}

#[test]
fn every_way_a_file_can_end_but_work_has_no_running_call() {
    let mut transcript = agent_called(&["Bash"]);
    transcript.last_open_call = runs("Bash", Some(AT_TOOL));

    assert_eq!(
        running_call(&transcript, Ending::ToolCall),
        runs("Bash", Some(AT_TOOL))
    );
    assert_eq!(
        running_call(&transcript, Ending::ForAgent),
        runs("Bash", Some(AT_TOOL))
    );
    assert_eq!(running_call(&transcript, Ending::Answer), None);
    assert_eq!(running_call(&transcript, Ending::BrokenOff), None);
    assert_eq!(running_call(&transcript, Ending::Nothing), None);
}

// How many subagents the agent runs: its open calls of `Agent` or `Task`.

/// How many subagents the end of a file with these lines says run.
fn subagents_of(lines: &[&str]) -> usize {
    read_with_ending(&lines.join("\n")).0.open_subagents
}

/// An entry of the agent that starts subagents, one call of `tool` for
/// each id, all in one message.
fn starts(tool: &str, ids: &[&str]) -> String {
    let calls: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(r#"{{"type":"tool_use","id":"{id}","name":"{tool}","input":{{"description":"look"}}}}"#)
        })
        .collect();
    format!(
        r#"{{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{{"id":"m1","stop_reason":"tool_use","content":[{}]}}}}"#,
        calls.join(",")
    )
}

/// The result of the call `id`, in the name of the user.
fn result_of(id: &str) -> String {
    format!(
        r#"{{"type":"user","timestamp":"2026-10-07T10:01:00Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"{id}","content":"x"}}]}}}}"#
    )
}

#[test]
fn every_open_call_of_agent_or_task_is_a_subagent_that_runs() {
    assert_eq!(subagents_of(&[PROMPT]), 0);
    // Other tools start no subagent.
    assert_eq!(subagents_of(&[PROMPT, TOOL]), 0);
    for tool in ["Agent", "Task"] {
        let one = starts(tool, &["a1"]);
        assert_eq!(subagents_of(&[PROMPT, one.as_str()]), 1, "{tool}");
        let done = result_of("a1");
        assert_eq!(
            subagents_of(&[PROMPT, one.as_str(), done.as_str()]),
            0,
            "{tool}"
        );
    }
    // Only the names exactly as Claude Code writes them.
    for other in ["agent", "TaskOutput", "Agents", "mcp__x__Agent"] {
        let call = starts(other, &["a1"]);
        assert_eq!(subagents_of(&[PROMPT, call.as_str()]), 0, "{other}");
    }
    // A call without an id can never end: it is not counted.
    let without_id = r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","name":"Agent","input":{}}]}}"#;
    assert_eq!(subagents_of(&[PROMPT, without_id]), 0);
}

#[test]
fn parallel_calls_in_one_message_are_counted_each_until_its_result() {
    let three = starts("Agent", &["a1", "a2", "a3"]);
    let (one, two, three_done) = (result_of("a1"), result_of("a2"), result_of("a3"));
    assert_eq!(subagents_of(&[PROMPT, three.as_str()]), 3);
    assert_eq!(subagents_of(&[PROMPT, three.as_str(), two.as_str()]), 2);
    assert_eq!(
        subagents_of(&[PROMPT, three.as_str(), two.as_str(), one.as_str()]),
        1
    );
    // The agent works while it waits for them.
    assert_eq!(
        state_of(&[PROMPT, three.as_str(), two.as_str(), one.as_str()]),
        AgentState::Working
    );
    assert_eq!(
        subagents_of(&[
            PROMPT,
            three.as_str(),
            two.as_str(),
            one.as_str(),
            three_done.as_str()
        ]),
        0
    );
    // Each in an entry of its own, with a Bash call among them.
    let first = starts("Task", &["t1"]);
    let second = starts("Agent", &["t2"]);
    assert_eq!(
        subagents_of(&[PROMPT, first.as_str(), TOOL, second.as_str()]),
        2
    );
}

#[test]
fn what_is_said_between_agent_and_subagent_counts_no_subagent() {
    let task = starts("Task", &["t"]);
    // The subagent starts a subagent of its own, and a result with the id of
    // the agent's call comes inside: both are not the agent's.
    let inside = r#"{"type":"assistant","isSidechain":true,"message":{"id":"s1","content":[{"type":"tool_use","id":"s","name":"Agent","input":{}}]}}"#;
    let inside_done = r#"{"type":"user","isSidechain":true,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"x"}]}}"#;
    assert_eq!(subagents_of(&[PROMPT, inside]), 0);
    assert_eq!(
        subagents_of(&[PROMPT, task.as_str(), inside, inside_done]),
        1
    );
}

#[test]
fn what_ends_open_calls_ends_the_count_of_subagents() {
    let two = starts("Agent", &["a1", "a2"]);
    let broken_off = r#"{"type":"user","timestamp":"2026-10-07T10:00:07Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#;
    let summary = r#"{"type":"user","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued."}}"#;
    for ending in [PROMPT, broken_off, summary, ANSWER] {
        assert_eq!(subagents_of(&[PROMPT, two.as_str(), ending]), 0, "{ending}");
    }
    // A note of Claude Code does not end them.
    assert_eq!(subagents_of(&[PROMPT, two.as_str(), META]), 2);
}

#[test]
fn no_more_subagents_are_counted_than_open_calls_are_kept() {
    let ids: Vec<String> = (0..100).map(|number| format!("a{number}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let many = starts("Agent", &ids);
    assert_eq!(subagents_of(&[PROMPT, many.as_str()]), 64);
}

// Fails if an entry of the agent without a reason for stopping is read as
// `Ending::Answer` again (the `else if content...` arm of `Reader::agent`
// in `transcript.rs`): then nobody can hold its "done" back, and a block
// in the middle of a message is told as the end of the turn (finding A6).
#[test]
fn an_answer_without_a_reason_for_stopping_is_told_apart_from_one_with_it() {
    let null_reason = r#"{"type":"assistant","message":{"stop_reason":null,"content":[{"type":"text","text":"I read the places."}]}}"#;
    let (told, ending, _) = told_by(&[PROMPT, null_reason]);
    assert_eq!((told, ending), (AgentState::Done, Ending::Unclosed));
    let closing = entry("assistant", "end_turn", TEXT);
    let (told, ending, _) = told_by(&[PROMPT, closing.as_str()]);
    assert_eq!((told, ending), (AgentState::Done, Ending::Answer));
    // Thoughts alone, without a reason: not closed either.
    let thoughts =
        r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"..."}]}}"#;
    assert_eq!(told_by(&[PROMPT, thoughts]).1, Ending::Unclosed);
}
