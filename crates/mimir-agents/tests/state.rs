//! What an agent is doing, told from the end of its session file. The rules
//! are those of the Go version (`agents/state.go`, with the cases of
//! `agents/state_test.go`); the two rules that go beyond it say so.
//!
//! What the Go version called idle is `Done` here: the agent ended its turn.
//! `Waiting` is for an agent that cannot go on without the user. A session
//! file shows that only when the agent called a tool that asks the user;
//! that an agent waits for a permission is known through its hook alone.

use mimir_agents::{
    last_answer, read_with_ending, state, AgentState, Ending, Part, Role, Transcript, Turn,
    TOOLS_THAT_ASK,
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
            Ending::Answer,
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
            Ending::Answer,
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
