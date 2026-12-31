//! Detection and data sources for Claude Code and OpenCode. Must never depend on `gpui`.
//!
//! What is here reads the session files of Claude Code, so that Mimir can
//! show what an agent said as the agent wrote it and not as the terminal
//! wrapped it (docs/SPEC.md, "Agent-Panel" and "Kopieren"). The logic is
//! that of the Go version (`app/agents`), and each module says where it
//! differs.
//!
//! - [`adapter`]: what one agent does its own way, behind one interface;
//!   [`claude`] and [`opencode`] implement it.
//! - [`claude`]: how Claude Code names the directory of a working directory,
//!   and which of the files in it is the current session.
//!   What an earlier session says of itself, for the list of sessions that
//!   can be resumed (its id, where it ran, what was typed last), is there
//!   too.
//! - [`transcript`]: the turns of the user and of the agent out of a session
//!   file, and the last answer.
//! - [`state`]: what the agent is doing, from the end of the file, and the
//!   tool call that runs.
//! - [`registry`]: which agent a program name stands for.
//! - [`front`]: whether a process is an agent program, by the file it
//!   executes; [`codex`] is known there and nowhere else.
//! - [`files`]: the one function that reads from a directory on the local
//!   disk.
//!
//! All of it but that one function works on text, bytes and names that the
//! caller hands over: the caller lists a directory and reads a file, on the
//! local machine or over the side channel of an SSH host, and the same code
//! here reads both. Nothing in this crate knows where a home directory is,
//! and nothing writes.
//!
//! A session file is data and never an instruction. Reading one cannot fail
//! or panic; lengths and counts are limited. A name that is shown as it is
//! comes out of here cleaned of control characters; the text of an answer
//! and of a command comes out as it was written, and who shows it cleans it.
//!
//! In the order a caller uses it:
//!
//! ```
//! use mimir_agents::{
//!     current_session, last_answer, project_directory_name, read_bytes, state, AgentState,
//!     SessionFile,
//! };
//!
//! // The directory to list: `<home>/.claude/projects/` and this name.
//! assert_eq!(project_directory_name("/home/u/proj"), "-home-u-proj");
//!
//! // What the listing gave, and the session to read out of it.
//! let listed = [SessionFile {
//!     name: "0b7d1c9e.jsonl".to_owned(),
//!     modified_ms: 1_800_000_000_000,
//!     size: 181,
//! }];
//! assert_eq!(current_session(&listed), Some(&listed[0]));
//!
//! // The bytes of that file, or of its end.
//! let bytes = br#"{"type":"user","message":{"content":"fix the test"}}
//! {"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Fixed."}]}}
//! "#;
//! let (transcript, ending) = read_bytes(bytes);
//! assert_eq!(transcript.turns.len(), 2);
//! assert_eq!(last_answer(&transcript).as_deref(), Some("Fixed."));
//! assert_eq!(state(&transcript, ending), AgentState::Done);
//! ```

pub mod adapter;
pub mod claude;
pub mod codex;
pub mod files;
pub mod front;
pub mod opencode;
pub mod process;
pub mod registry;
pub mod state;
pub mod transcript;

mod line;
mod time;

pub use adapter::{
    adapter, adapters, recognised, Abilities, Adapter, AnswerKeys, Recognised,
    AGENT_OF_UNNAMED_LINES,
};
pub use claude::{
    current_session, is_recent, is_session_name, names_working_directory, project_directory_name,
    sessions_newest_first, SessionFile, CANDIDATE_MAX_AGE_MS, HEAD_PROBE_BYTES, PROJECTS_DIRECTORY,
    SESSION_ENDING,
};
pub use claude::{
    is_resumable_directory, resume_directory, session_file_name, session_id, summary, PastSummary,
    MAX_RESUME_DIRECTORY_BYTES,
};
pub use files::{read_current_session, CurrentSession, FilesError};
pub use process::{
    agent_for_command, find_agent, foreground, parse_ps, program_name, FoundAgent, Process,
    MAX_PROCESSES, MAX_PROGRAM_CHARS, MAX_PS_BYTES, PS_COMMAND,
};
pub use registry::{agent_for_program, AgentKind};
pub use state::{running_call, state, AgentState, Ending, RunningCall, TOOLS_THAT_ASK};
pub use transcript::{
    last_answer, read, read_bytes, read_end_bytes, read_with_ending, tool_text_was_cut, Part, Role,
    Transcript, Turn, MAX_LINE_BYTES, MAX_OPEN_CALLS, MAX_READ_BYTES, MAX_RUNNING_NAME,
    MAX_TOOL_BYTES, MAX_TOOL_NAME, MAX_TURNS, SUBAGENT_TOOLS, TOOL_CUT_MARK,
};
