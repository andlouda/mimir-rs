//! The control interface as it is on the wire: one JSON object per line.
//! Clients outside this repository rely on it, so a change here is a change
//! of the interface and needs a new `PROTOCOL`.

use std::fmt::Debug;

use mimir_proto::control::{
    AgentInfo, AgentStatus, Change, ClientMessage, FolderInfo, HelloKey, Level, Levels, NamedKey,
    Page, PaneInfo, PaneRights, PaneSide, ReadWhat, ReferenceKind, RefusalCode, ServerMessage,
    SetInfo, Side, Tool, ToolAccess, WaitUntil, WaitingInfo, WindowPart, MAX_AGENT_DIRECTORY,
    MAX_LINE, MAX_PART_WIDTH, MAX_RESIZE_PERCENT, MAX_WAIT_MS, PROTOCOL, TEXT_SIZES, THIS_MACHINE,
};
use mimir_proto::{AgentKind, AgentState, WaitsFor};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

/// `message` is written as exactly `wire` and read back from it.
fn pinned<T>(message: &T, wire: &str)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    assert_eq!(serde_json::to_string(message).unwrap(), wire);
    assert_eq!(&serde_json::from_str::<T>(wire).unwrap(), message, "{wire}");
}

/// `wire` is not read as a `T`.
fn refused<T: DeserializeOwned + Debug>(wire: &str) {
    let read: Result<T, _> = serde_json::from_str(wire);
    assert!(read.is_err(), "{wire} was read as {read:?}");
}

/// The place of a tool among the variants. A new tool does not compile
/// until it stands here, and the tests below then ask for it in
/// `every_tool` and in the table of levels.
fn place(tool: &Tool) -> usize {
    match tool {
        Tool::ListPanes {} => 0,
        Tool::ReadPane { .. } => 1,
        Tool::FocusPane { .. } => 2,
        Tool::OpenPane { .. } => 3,
        Tool::MinimizePane { .. } => 4,
        Tool::RestorePane { .. } => 5,
        Tool::ZoomPane { .. } => 6,
        Tool::WriteText { .. } => 7,
        Tool::SendEnter { .. } => 8,
        Tool::ClosePane { .. } => 9,
        Tool::ListProfiles {} => 10,
        Tool::ConnectProfile { .. } => 11,
        Tool::ListHostSessions { .. } => 12,
        Tool::OpenHostSession { .. } => 13,
        Tool::EndHostSession { .. } => 14,
        Tool::ReadAgent { .. } => 15,
        Tool::SendKey { .. } => 16,
        Tool::OpenReference { .. } => 17,
        Tool::OpenLink { .. } => 18,
        Tool::RunCommand { .. } => 19,
        Tool::ReadInbox {} => 20,
        Tool::ShowInbox {} => 21,
        Tool::ShowAgentPanel { .. } => 22,
        Tool::HideAgentPanel {} => 23,
        Tool::DetachPane { .. } => 24,
        Tool::SetTextSize { .. } => 25,
        Tool::NamePane { .. } => 26,
        Tool::ListFolders {} => 27,
        Tool::CreateFolder { .. } => 28,
        Tool::MoveToFolder { .. } => 29,
        Tool::RemoveFolder { .. } => 30,
        Tool::RenameFolder { .. } => 31,
        Tool::MoveFolder { .. } => 32,
        Tool::ShowTerminalOverview {} => 33,
        Tool::ShowAgentOverview {} => 34,
        Tool::WaitFor { .. } => 35,
        Tool::CurrentAccess {} => 36,
        Tool::ReadRecord { .. } => 37,
        Tool::ListForwards {} => 38,
        Tool::AddForward { .. } => 39,
        Tool::RemoveForward { .. } => 40,
        Tool::ShowSidebar {} => 41,
        Tool::HideSidebar {} => 42,
        Tool::ShowPage { .. } => 43,
        Tool::FoldGroup { .. } => 44,
        Tool::ResizeSplit { .. } => 45,
        Tool::SetWidth { .. } => 46,
        Tool::MovePane { .. } => 47,
        Tool::ListPaneRights {} => 48,
        Tool::ListAgentSessions { .. } => 49,
        Tool::ResumeAgentSession { .. } => 50,
        Tool::EndAutoMode { .. } => 51,
        Tool::HeldCall { .. } => 52,
    }
}

/// One call of every tool, in the order of the variants, with its line.
fn every_tool() -> Vec<(Tool, &'static str)> {
    vec![
        (Tool::ListPanes {}, r#"{"type":"list_panes"}"#),
        (
            Tool::ReadPane {
                pane: 3,
                what: ReadWhat::Screen,
                lines: None,
                since: None,
            },
            r#"{"type":"read_pane","pane":3,"what":"screen"}"#,
        ),
        (
            Tool::FocusPane { pane: 3 },
            r#"{"type":"focus_pane","pane":3}"#,
        ),
        (
            Tool::OpenPane {
                beside: Some(3),
                side: Some(Side::Right),
                name: None,
            },
            r#"{"type":"open_pane","beside":3,"side":"right"}"#,
        ),
        (
            Tool::MinimizePane { pane: 3 },
            r#"{"type":"minimize_pane","pane":3}"#,
        ),
        (
            Tool::RestorePane { pane: 3 },
            r#"{"type":"restore_pane","pane":3}"#,
        ),
        (
            Tool::ZoomPane { pane: 3 },
            r#"{"type":"zoom_pane","pane":3}"#,
        ),
        (
            Tool::WriteText {
                pane: 3,
                text: "ls -la".into(),
            },
            r#"{"type":"write_text","pane":3,"text":"ls -la"}"#,
        ),
        (
            Tool::SendEnter { pane: 3 },
            r#"{"type":"send_enter","pane":3}"#,
        ),
        (
            Tool::ClosePane { pane: 3 },
            r#"{"type":"close_pane","pane":3}"#,
        ),
        (Tool::ListProfiles {}, r#"{"type":"list_profiles"}"#),
        (
            Tool::ConnectProfile {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                name: None,
            },
            r#"{"type":"connect_profile","profile":"0123456789abcdef0123456789abcdef"}"#,
        ),
        (
            Tool::ListHostSessions {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
            },
            r#"{"type":"list_host_sessions","profile":"0123456789abcdef0123456789abcdef"}"#,
        ),
        (
            Tool::OpenHostSession {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                session: "mimir-01234567-0123456789ab".to_owned(),
                name: None,
            },
            r#"{"type":"open_host_session","profile":"0123456789abcdef0123456789abcdef","session":"mimir-01234567-0123456789ab"}"#,
        ),
        (
            Tool::EndHostSession {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                session: "mimir-01234567-0123456789ab".to_owned(),
            },
            r#"{"type":"end_host_session","profile":"0123456789abcdef0123456789abcdef","session":"mimir-01234567-0123456789ab"}"#,
        ),
        (
            Tool::ReadAgent { pane: 3 },
            r#"{"type":"read_agent","pane":3}"#,
        ),
        (
            Tool::SendKey {
                pane: 3,
                key: NamedKey::Down,
            },
            r#"{"type":"send_key","pane":3,"key":"down"}"#,
        ),
        (
            Tool::OpenReference {
                pane: 3,
                kind: ReferenceKind::MergeRequest,
                number: 482,
            },
            r#"{"type":"open_reference","pane":3,"kind":"merge_request","number":482}"#,
        ),
        (
            Tool::OpenLink {
                url: "https://example.org/a".to_owned(),
            },
            r#"{"type":"open_link","url":"https://example.org/a"}"#,
        ),
        (
            Tool::RunCommand {
                pane: 3,
                command: "git status".to_owned(),
            },
            r#"{"type":"run_command","pane":3,"command":"git status"}"#,
        ),
        (Tool::ReadInbox {}, r#"{"type":"read_inbox"}"#),
        (Tool::ShowInbox {}, r#"{"type":"show_inbox"}"#),
        (
            Tool::ShowAgentPanel { pane: 3 },
            r#"{"type":"show_agent_panel","pane":3}"#,
        ),
        (Tool::HideAgentPanel {}, r#"{"type":"hide_agent_panel"}"#),
        (
            Tool::DetachPane { pane: 3 },
            r#"{"type":"detach_pane","pane":3}"#,
        ),
        (
            Tool::SetTextSize { size: 16 },
            r#"{"type":"set_text_size","size":16}"#,
        ),
        (
            Tool::NamePane {
                pane: 3,
                name: "build".to_owned(),
            },
            r#"{"type":"name_pane","pane":3,"name":"build"}"#,
        ),
        (Tool::ListFolders {}, r#"{"type":"list_folders"}"#),
        (
            Tool::CreateFolder {
                name: "mimir".to_owned(),
            },
            r#"{"type":"create_folder","name":"mimir"}"#,
        ),
        (
            Tool::MoveToFolder {
                pane: 3,
                folder: Some(FOLDER.to_owned()),
            },
            r#"{"type":"move_to_folder","pane":3,"folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa"}"#,
        ),
        (
            Tool::RemoveFolder {
                folder: FOLDER.to_owned(),
            },
            r#"{"type":"remove_folder","folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa"}"#,
        ),
        (
            Tool::RenameFolder {
                folder: FOLDER.to_owned(),
                name: "ops".to_owned(),
            },
            r#"{"type":"rename_folder","folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa","name":"ops"}"#,
        ),
        (
            Tool::MoveFolder {
                folder: FOLDER.to_owned(),
                up: true,
            },
            r#"{"type":"move_folder","folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa","up":true}"#,
        ),
        (
            Tool::ShowTerminalOverview {},
            r#"{"type":"show_terminal_overview"}"#,
        ),
        (
            Tool::ShowAgentOverview {},
            r#"{"type":"show_agent_overview"}"#,
        ),
        (
            Tool::WaitFor {
                pane: 3,
                until: Some(WaitUntil::Waiting),
                timeout_ms: 5000,
            },
            r#"{"type":"wait_for","pane":3,"until":"waiting","timeout_ms":5000}"#,
        ),
        (Tool::CurrentAccess {}, r#"{"type":"current_access"}"#),
        (
            Tool::ReadRecord {
                pane: 3,
                limit: None,
            },
            r#"{"type":"read_record","pane":3}"#,
        ),
        (Tool::ListForwards {}, r#"{"type":"list_forwards"}"#),
        (
            Tool::AddForward {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                local_port: 3000,
                remote_host: None,
                remote_port: 3000,
            },
            r#"{"type":"add_forward","profile":"0123456789abcdef0123456789abcdef","local_port":3000,"remote_port":3000}"#,
        ),
        (
            Tool::RemoveForward {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                local_port: 3000,
            },
            r#"{"type":"remove_forward","profile":"0123456789abcdef0123456789abcdef","local_port":3000}"#,
        ),
        (Tool::ShowSidebar {}, r#"{"type":"show_sidebar"}"#),
        (Tool::HideSidebar {}, r#"{"type":"hide_sidebar"}"#),
        (
            Tool::ShowPage { page: Page::Log },
            r#"{"type":"show_page","page":"log"}"#,
        ),
        (
            Tool::FoldGroup {
                folder: None,
                host: None,
                pane: Some(3),
                folded: true,
            },
            r#"{"type":"fold_group","pane":3,"folded":true}"#,
        ),
        (
            Tool::ResizeSplit {
                pane: 3,
                side: Side::Below,
                percent: -10,
            },
            r#"{"type":"resize_split","pane":3,"side":"below","percent":-10}"#,
        ),
        (
            Tool::SetWidth {
                part: WindowPart::AgentPanel,
                width: 500,
            },
            r#"{"type":"set_width","part":"agent_panel","width":500}"#,
        ),
        (
            Tool::MovePane {
                pane: 3,
                beside: 1,
                side: PaneSide::Above,
            },
            r#"{"type":"move_pane","pane":3,"beside":1,"side":"above"}"#,
        ),
        (Tool::ListPaneRights {}, r#"{"type":"list_pane_rights"}"#),
        (
            Tool::ListAgentSessions {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
            },
            r#"{"type":"list_agent_sessions","profile":"0123456789abcdef0123456789abcdef"}"#,
        ),
        (
            Tool::ResumeAgentSession {
                profile: THIS_MACHINE.to_owned(),
                project: "-home-u-proj".to_owned(),
                session: "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e".to_owned(),
                name: None,
            },
            r#"{"type":"resume_agent_session","profile":"local","project":"-home-u-proj","session":"0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e"}"#,
        ),
        (
            Tool::EndAutoMode { pane: 3 },
            r#"{"type":"end_auto_mode","pane":3}"#,
        ),
        (
            Tool::HeldCall {
                pane: 3,
                question: None,
                allow: None,
            },
            r#"{"type":"held_call","pane":3}"#,
        ),
        (
            Tool::HeldCall {
                pane: 3,
                question: Some(7),
                allow: Some(false),
            },
            r#"{"type":"held_call","pane":3,"question":7,"allow":false}"#,
        ),
    ]
}

/// The id of a folder, as the store makes ids.
const FOLDER: &str = "5f0c2a9e7b3d41c8a6e2f90b1d47c3aa";

fn write(text: &str) -> Tool {
    Tool::WriteText {
        pane: 1,
        text: text.into(),
    }
}

fn key(key: NamedKey) -> Tool {
    Tool::SendKey { pane: 1, key }
}

#[test]
fn the_version_and_the_longest_line() {
    assert_eq!(PROTOCOL, 1);
    assert_eq!(MAX_LINE, 4 * 1024 * 1024);
}

#[test]
fn every_tool_on_the_wire() {
    for (tool, wire) in every_tool() {
        pinned(&tool, wire);
    }
}

#[test]
fn the_other_forms_of_the_tools() {
    pinned(
        &Tool::ReadPane {
            pane: 0,
            what: ReadWhat::Scrollback,
            lines: None,
            since: None,
        },
        r#"{"type":"read_pane","pane":0,"what":"scrollback"}"#,
    );
    pinned(
        &Tool::ReadPane {
            pane: u64::MAX,
            what: ReadWhat::LastOutput,
            lines: None,
            since: None,
        },
        r#"{"type":"read_pane","pane":18446744073709551615,"what":"last_output"}"#,
    );
    // Only the last lines, and only after a marker.
    pinned(
        &Tool::ReadPane {
            pane: 2,
            what: ReadWhat::Scrollback,
            lines: Some(40),
            since: Some(1234),
        },
        r#"{"type":"read_pane","pane":2,"what":"scrollback","lines":40,"since":1234}"#,
    );
    // A pane that is opened without saying where.
    pinned(
        &Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        },
        r#"{"type":"open_pane"}"#,
    );
    pinned(
        &Tool::OpenPane {
            beside: Some(3),
            side: Some(Side::Below),
            name: None,
        },
        r#"{"type":"open_pane","beside":3,"side":"below"}"#,
    );
    pinned(
        &Tool::OpenPane {
            beside: Some(3),
            side: None,
            name: None,
        },
        r#"{"type":"open_pane","beside":3}"#,
    );
    // A pane opened under a name.
    pinned(
        &Tool::OpenPane {
            beside: None,
            side: None,
            name: Some("logs".to_owned()),
        },
        r#"{"type":"open_pane","name":"logs"}"#,
    );
    // A name is a pane's and nothing else; one without its pane or its
    // name is not understood.
    refused::<Tool>(r#"{"type":"name_pane","name":"x"}"#);
    refused::<Tool>(r#"{"type":"name_pane","pane":1}"#);
    refused::<Tool>(r#"{"type":"name_pane","pane":1,"name":"x","always":true}"#);
    // Said aloud, "nowhere" reads the same as left out.
    assert_eq!(
        serde_json::from_str::<Tool>(r#"{"type":"open_pane","beside":null,"side":null}"#).unwrap(),
        Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        }
    );
    pinned(
        &write("größer ✓ \"quoted\" a\\b\tc"),
        r#"{"type":"write_text","pane":1,"text":"größer ✓ \"quoted\" a\\b\tc"}"#,
    );
}

#[test]
fn a_pane_opened_on_a_host_may_carry_a_name_and_the_old_form_stays() {
    // Owner, 21 December 2026: a name only with the user's yes, or when
    // the pane is made. Opening on a host makes one, like open_pane.
    let profile = "0123456789abcdef0123456789abcdef";
    let session = "mimir-01234567-0123456789ab";
    pinned(
        &Tool::ConnectProfile {
            profile: profile.to_owned(),
            name: Some("prod-db".to_owned()),
        },
        r#"{"type":"connect_profile","profile":"0123456789abcdef0123456789abcdef","name":"prod-db"}"#,
    );
    pinned(
        &Tool::OpenHostSession {
            profile: profile.to_owned(),
            session: session.to_owned(),
            name: Some("logs".to_owned()),
        },
        r#"{"type":"open_host_session","profile":"0123456789abcdef0123456789abcdef","session":"mimir-01234567-0123456789ab","name":"logs"}"#,
    );
    // Without a name the line is what it was before, and a name said as
    // null is no name.
    pinned(
        &Tool::ConnectProfile {
            profile: profile.to_owned(),
            name: None,
        },
        r#"{"type":"connect_profile","profile":"0123456789abcdef0123456789abcdef"}"#,
    );
    assert_eq!(
        serde_json::from_str::<Tool>(&format!(
            r#"{{"type":"open_host_session","profile":"{profile}","session":"{session}","name":null}}"#
        ))
        .unwrap(),
        Tool::OpenHostSession {
            profile: profile.to_owned(),
            session: session.to_owned(),
            name: None,
        }
    );
    // A name is text, nothing else; the session and the profile stay
    // required.
    refused::<Tool>(&format!(
        r#"{{"type":"connect_profile","profile":"{profile}","name":7}}"#
    ));
    refused::<Tool>(r#"{"type":"connect_profile","name":"x"}"#);
    refused::<Tool>(&format!(
        r#"{{"type":"open_host_session","profile":"{profile}","name":"x"}}"#
    ));
    // The interface is the same version: old clients send what they sent.
    assert_eq!(PROTOCOL, 1);
}

#[test]
fn the_names_are_those_of_all_variants() {
    let tools = every_tool();

    // Every variant once, in order.
    let places: Vec<usize> = tools.iter().map(|(tool, _)| place(tool)).collect();
    assert_eq!(places, (0..Tool::NAMES.len()).collect::<Vec<_>>());

    for ((tool, wire), name) in tools.iter().zip(Tool::NAMES) {
        assert_eq!(tool.name(), name);
        let line: Value = serde_json::from_str(wire).unwrap();
        assert_eq!(line["type"], name, "{wire}");
    }
}

#[test]
fn the_level_of_every_tool() {
    let screen = |what| Tool::ReadPane {
        pane: 1,
        what,
        lines: None,
        since: None,
    };
    let table = [
        (Tool::ListPanes {}, Level::Read),
        (screen(ReadWhat::Screen), Level::Read),
        (screen(ReadWhat::Scrollback), Level::Read),
        (screen(ReadWhat::LastOutput), Level::Read),
        (Tool::FocusPane { pane: 1 }, Level::Navigate),
        (
            Tool::OpenPane {
                beside: None,
                side: None,
                name: None,
            },
            Level::Navigate,
        ),
        (
            Tool::OpenPane {
                beside: Some(1),
                side: Some(Side::Below),
                name: None,
            },
            Level::Navigate,
        ),
        (Tool::MinimizePane { pane: 1 }, Level::Navigate),
        (Tool::RestorePane { pane: 1 }, Level::Navigate),
        (Tool::ZoomPane { pane: 1 }, Level::Navigate),
        // Plain text, however long or strange, is only written.
        (write(""), Level::Write),
        (write("cargo test --workspace"), Level::Write),
        (write("größer ✓ 日本語"), Level::Write),
        (write("rm -rf / # still only text"), Level::Write),
        // Tab makes a shell complete, which runs programs.
        (write("a\tb"), Level::Run),
        // A line break is Enter, in every form it has.
        (write("ls\n"), Level::Run),
        (write("ls\r"), Level::Run),
        (write("a\r\nb"), Level::Run),
        (write("\nls"), Level::Run),
        (write("a\u{0B}b"), Level::Run),
        (write("a\u{0C}b"), Level::Run),
        (write("a\u{85}b"), Level::Run),
        (write("a\u{2028}b"), Level::Run),
        (write("a\u{2029}b"), Level::Run),
        // Other control characters are key presses, not text.
        (write("\u{03}"), Level::Run),
        (write("exit\u{04}"), Level::Run),
        (write("a\u{0F}"), Level::Run),
        (write("\u{1B}[201~ls"), Level::Run),
        (write("a\u{7F}"), Level::Run),
        (write("a\u{9B}b"), Level::Run),
        (write("\u{0}"), Level::Run),
        (Tool::SendEnter { pane: 1 }, Level::Run),
        (Tool::ClosePane { pane: 1 }, Level::Run),
        // Which profiles there are can be read like the list of panes.
        (Tool::ListProfiles {}, Level::Read),
        // A connection to another machine is never made without the
        // user's yes: the highest level, which asks every time.
        (
            Tool::ConnectProfile {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                name: None,
            },
            Level::Run,
        ),
        // Which sessions run on a host without a pane is a look.
        (
            Tool::ListHostSessions {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
            },
            Level::Read,
        ),
        // A pane for one of them reaches the host, and ending one ends a
        // program there: both ask the user every time.
        (
            Tool::OpenHostSession {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                session: "mimir-01234567-0123456789ab".to_owned(),
                name: None,
            },
            Level::Run,
        ),
        (
            Tool::EndHostSession {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                session: "mimir-01234567-0123456789ab".to_owned(),
            },
            Level::Run,
        ),
        // Which agent runs in a pane is told to whoever may read the
        // pane: the level of `read_pane`.
        (Tool::ReadAgent { pane: 1 }, Level::Read),
        // A key that only moves or changes text is written like text; one
        // that triggers, aborts or ends something runs, like Enter.
        (key(NamedKey::Up), Level::Write),
        (key(NamedKey::Down), Level::Write),
        (key(NamedKey::Left), Level::Write),
        (key(NamedKey::Right), Level::Write),
        (key(NamedKey::Home), Level::Write),
        (key(NamedKey::End), Level::Write),
        (key(NamedKey::PageUp), Level::Write),
        (key(NamedKey::PageDown), Level::Write),
        (key(NamedKey::Tab), Level::Write),
        (key(NamedKey::ShiftTab), Level::Write),
        (key(NamedKey::Backspace), Level::Write),
        (key(NamedKey::Delete), Level::Write),
        (key(NamedKey::Escape), Level::Run),
        (key(NamedKey::CtrlC), Level::Run),
        (key(NamedKey::CtrlD), Level::Run),
        // Opening an address in the browser navigates. What an address can
        // carry out is met by the rules of the gate, not by a higher level.
        (
            Tool::OpenReference {
                pane: 1,
                kind: ReferenceKind::Issue,
                number: 1,
            },
            Level::Navigate,
        ),
        (
            Tool::OpenLink {
                url: "https://example.org/".to_owned(),
            },
            Level::Navigate,
        ),
        // A command runs, whatever it is; the gate judges it besides.
        (
            Tool::RunCommand {
                pane: 1,
                command: "ls".to_owned(),
            },
            Level::Run,
        ),
        // Who waits is read like the list of panes; showing or hiding the
        // inbox and the agent panel arranges the window.
        (Tool::ReadInbox {}, Level::Read),
        (Tool::ShowInbox {}, Level::Navigate),
        (Tool::ShowAgentPanel { pane: 1 }, Level::Navigate),
        (Tool::HideAgentPanel {}, Level::Navigate),
        // A pane that is let go ends nothing: its program runs on in its
        // session, as for a pane that is minimised.
        (Tool::DetachPane { pane: 1 }, Level::Navigate),
        // The text size arranges the window as well.
        (Tool::SetTextSize { size: 18 }, Level::Navigate),
        // A name decides which pane the user takes for which: asked every
        // time, at the highest level. One given at the start is opening.
        (
            Tool::NamePane {
                pane: 1,
                name: "build".to_owned(),
            },
            Level::Run,
        ),
        (
            Tool::NamePane {
                pane: 1,
                name: String::new(),
            },
            Level::Run,
        ),
        (
            Tool::OpenPane {
                beside: Some(1),
                side: None,
                name: Some("build".to_owned()),
            },
            Level::Navigate,
        ),
        // The folders are read like the panes and arranged like them. A
        // folder's name is asked every time, like a pane's.
        (Tool::ListFolders {}, Level::Read),
        (
            Tool::CreateFolder {
                name: "mimir".to_owned(),
            },
            Level::Navigate,
        ),
        (
            Tool::MoveToFolder {
                pane: 1,
                folder: Some(FOLDER.to_owned()),
            },
            Level::Navigate,
        ),
        (
            Tool::MoveToFolder {
                pane: 1,
                folder: None,
            },
            Level::Navigate,
        ),
        (
            Tool::RemoveFolder {
                folder: FOLDER.to_owned(),
            },
            Level::Navigate,
        ),
        (
            Tool::RenameFolder {
                folder: FOLDER.to_owned(),
                name: "ops".to_owned(),
            },
            Level::Run,
        ),
        (
            Tool::MoveFolder {
                folder: FOLDER.to_owned(),
                up: false,
            },
            Level::Navigate,
        ),
        // The overview only arranges the window, as the inbox does: it
        // reads nothing for the client.
        (Tool::ShowTerminalOverview {}, Level::Navigate),
        (Tool::ShowAgentOverview {}, Level::Navigate),
        // Waiting reads the state of an agent, as the list of panes does.
        (
            Tool::WaitFor {
                pane: 1,
                until: None,
                timeout_ms: 1,
            },
            Level::Read,
        ),
        // What the client itself may do is read like the list of panes.
        (Tool::CurrentAccess {}, Level::Read),
        // And so is what holds in the panes a client may see.
        (Tool::ListPaneRights {}, Level::Read),
        // The no to auto mode of a pane, which nobody asks about.
        (Tool::EndAutoMode { pane: 3 }, Level::Navigate),
        // The held calls of a pane are read like the pane; answering one
        // lets a command of another agent run or not.
        (
            Tool::HeldCall {
                pane: 3,
                question: None,
                allow: None,
            },
            Level::Read,
        ),
        (
            Tool::HeldCall {
                pane: 3,
                question: Some(7),
                allow: Some(true),
            },
            Level::Run,
        ),
        (
            Tool::ReadRecord {
                pane: 3,
                limit: None,
            },
            Level::Read,
        ),
        // Which ports are forwarded is a look. Opening one listens on this
        // machine for a host: asked every time. Ending one only closes.
        (Tool::ListForwards {}, Level::Read),
        (
            Tool::AddForward {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                local_port: 3000,
                remote_host: Some("127.0.0.1".to_owned()),
                remote_port: 3000,
            },
            Level::Run,
        ),
        (
            Tool::RemoveForward {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                local_port: 3000,
            },
            Level::Navigate,
        ),
        // Arranging the window as the keys and the pointer do: navigating,
        // and asked by nobody.
        (Tool::ShowSidebar {}, Level::Navigate),
        (Tool::HideSidebar {}, Level::Navigate),
        (Tool::ShowPage { page: Page::Log }, Level::Navigate),
        (
            Tool::FoldGroup {
                folder: Some(FOLDER.to_owned()),
                host: None,
                pane: None,
                folded: false,
            },
            Level::Navigate,
        ),
        (
            Tool::ResizeSplit {
                pane: 1,
                side: Side::Right,
                percent: 20,
            },
            Level::Navigate,
        ),
        (
            Tool::SetWidth {
                part: WindowPart::Sidebar,
                width: 300,
            },
            Level::Navigate,
        ),
        (
            Tool::MovePane {
                pane: 1,
                beside: 2,
                side: PaneSide::Left,
            },
            Level::Navigate,
        ),
        // The earlier sessions of an agent are read like the sessions
        // without a pane; resuming one opens a pane and types into it.
        (
            Tool::ListAgentSessions {
                profile: THIS_MACHINE.to_owned(),
            },
            Level::Read,
        ),
        (
            Tool::ResumeAgentSession {
                profile: THIS_MACHINE.to_owned(),
                project: "-home-u-proj".to_owned(),
                session: "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e".to_owned(),
                name: Some("resumed".to_owned()),
            },
            Level::Run,
        ),
    ];

    // No variant is missing from the table.
    let mut places: Vec<usize> = table.iter().map(|(tool, _)| place(tool)).collect();
    places.sort_unstable();
    places.dedup();
    assert_eq!(places, (0..Tool::NAMES.len()).collect::<Vec<_>>());

    for (tool, level) in &table {
        assert_eq!(tool.level(), *level, "{tool:?}");
    }
}

#[test]
fn the_pane_a_tool_touches() {
    assert_eq!(Tool::ListPanes {}.pane(), None);
    assert_eq!(
        Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        }
        .pane(),
        None
    );
    assert_eq!(
        Tool::OpenPane {
            beside: Some(8),
            side: Some(Side::Right),
            name: None,
        }
        .pane(),
        Some(8)
    );
    for (tool, _) in every_tool() {
        match tool {
            // The lists touch no pane, a connection makes a new one, and
            // a session on a host is named by its own name.
            Tool::ListPanes {}
            | Tool::ListProfiles {}
            | Tool::ConnectProfile { .. }
            | Tool::ListHostSessions { .. }
            | Tool::OpenHostSession { .. }
            | Tool::EndHostSession { .. }
            | Tool::OpenLink { .. }
            // Who waits, the inbox and the side as a whole name no pane.
            | Tool::ReadInbox {}
            | Tool::ShowInbox {}
            | Tool::HideAgentPanel {}
            // The text size is the whole window's.
            | Tool::SetTextSize { .. }
            // A folder is named by its id; only putting a pane into one
            // or taking it out touches a pane.
            | Tool::ListFolders {}
            | Tool::CreateFolder { .. }
            | Tool::RemoveFolder { .. }
            | Tool::RenameFolder { .. }
            | Tool::MoveFolder { .. }
            // The overview is the whole window's, as the inbox is.
            | Tool::ShowTerminalOverview {}
            | Tool::ShowAgentOverview {}
            // What a client may do is its own, not a pane's.
            | Tool::CurrentAccess {}
            // It tells of every pane at once and names none.
            | Tool::ListPaneRights {}
            // An earlier session is named by its host, its project and its
            // id; the pane it gets is a new one.
            | Tool::ListAgentSessions { .. }
            | Tool::ResumeAgentSession { .. }
            // A forward belongs to a profile, not to a pane.
            | Tool::ListForwards {}
            | Tool::AddForward { .. }
            | Tool::RemoveForward { .. }
            // The sidebar, a page and a width are the whole window's.
            | Tool::ShowSidebar {}
            | Tool::HideSidebar {}
            | Tool::ShowPage { .. }
            | Tool::SetWidth { .. } => {
                assert_eq!(tool.pane(), None, "{tool:?}")
            }
            other => assert_eq!(other.pane(), Some(3), "{other:?}"),
        }
    }
}

#[test]
fn a_level_is_its_number() {
    let numbers: Vec<u8> = Level::ALL.iter().map(|level| level.number()).collect();
    assert_eq!(numbers, [1, 2, 3, 4]);
    pinned(&Level::Read, "1");
    pinned(&Level::Navigate, "2");
    pinned(&Level::Write, "3");
    pinned(&Level::Run, "4");
    assert!(Level::Read < Level::Navigate);
    assert!(Level::Navigate < Level::Write);
    assert!(Level::Write < Level::Run);
}

#[test]
fn a_level_of_0_or_5_is_refused() {
    for wire in [
        "0", "5", "-1", "255", "256", "1.0", "1.5", "\"1\"", "\"read\"", "null", "true", "[1]",
        "{}",
    ] {
        refused::<Level>(wire);
    }
}

#[test]
fn the_levels_that_are_on_at_first() {
    let levels = Levels::default();

    assert_eq!(
        levels,
        Levels {
            read: true,
            navigate: true,
            write: false,
            run: false,
        }
    );
    assert!(levels.allows(Level::Read));
    assert!(levels.allows(Level::Navigate));
    assert!(!levels.allows(Level::Write));
    assert!(!levels.allows(Level::Run));
    pinned(
        &levels,
        r#"{"read":true,"navigate":true,"write":false,"run":false}"#,
    );
}

#[test]
fn every_level_has_its_own_switch() {
    let only_run = Levels {
        read: false,
        navigate: false,
        write: false,
        run: true,
    };

    assert!(only_run.allows(Level::Run));
    for lower in [Level::Read, Level::Navigate, Level::Write] {
        assert!(!only_run.allows(lower), "{lower:?}");
    }
    let all = Levels {
        read: true,
        navigate: true,
        write: true,
        run: true,
    };
    for level in Level::ALL {
        assert!(all.allows(level), "{level:?}");
    }
}

#[test]
fn what_a_client_says() {
    pinned(
        &ClientMessage::Hello {
            protocol: PROTOCOL,
            role: "mcp".into(),
            name: "claude-code".into(),
            key: None,
        },
        r#"{"type":"hello","protocol":1,"role":"mcp","name":"claude-code"}"#,
    );
    let with_key = ClientMessage::Hello {
        protocol: PROTOCOL,
        role: "mcp".into(),
        name: "claude-code".into(),
        key: Some(HelloKey::new("mimir_00".into())),
    };
    pinned(
        &with_key,
        r#"{"type":"hello","protocol":1,"role":"mcp","name":"claude-code","key":"mimir_00"}"#,
    );
    // The key is a secret: no message that is printed says it.
    assert!(!format!("{with_key:?}").contains("mimir_00"));
    pinned(
        &ClientMessage::Call {
            id: 7,
            tool: Tool::ReadPane {
                pane: 3,
                what: ReadWhat::Screen,
                lines: None,
                since: None,
            },
        },
        r#"{"type":"call","id":7,"tool":{"type":"read_pane","pane":3,"what":"screen"}}"#,
    );
    pinned(
        &ClientMessage::Call {
            id: u64::MAX,
            tool: Tool::ListPanes {},
        },
        r#"{"type":"call","id":18446744073709551615,"tool":{"type":"list_panes"}}"#,
    );
    // Every tool travels inside a call as it stands alone.
    for (tool, wire) in every_tool() {
        pinned(
            &ClientMessage::Call { id: 1, tool },
            &format!(r#"{{"type":"call","id":1,"tool":{wire}}}"#),
        );
    }
}

#[test]
fn what_mimir_answers() {
    pinned(
        &ServerMessage::Welcome {
            protocol: PROTOCOL,
            levels: Levels::default(),
            guide: "Read first.".into(),
        },
        concat!(
            r#"{"type":"welcome","protocol":1,"#,
            r#""levels":{"read":true,"navigate":true,"write":false,"run":false},"#,
            r#""guide":"Read first."}"#
        ),
    );
    pinned(
        &ServerMessage::Done {
            id: 7,
            changed: None,
        },
        r#"{"type":"done","id":7}"#,
    );
    pinned(
        &ServerMessage::Panes {
            id: 7,
            panes: vec![
                PaneInfo {
                    pane: 1,
                    title: "vim".into(),
                    host: "pi".into(),
                    active: true,
                    minimized: false,
                    zoomed: false,
                    name: None,
                    agent: None,
                    tmux: false,
                    folder: None,
                    simple_commands_unasked: false,
                },
                PaneInfo {
                    pane: 4,
                    title: String::new(),
                    host: String::new(),
                    active: false,
                    minimized: true,
                    zoomed: true,
                    name: None,
                    agent: None,
                    tmux: false,
                    folder: None,
                    simple_commands_unasked: false,
                },
            ],
            isolated: 2,
            auto_mode: Vec::new(),
            boxed: Vec::new(),
        },
        concat!(
            r#"{"type":"panes","id":7,"panes":["#,
            r#"{"pane":1,"title":"vim","host":"pi","#,
            r#""active":true,"minimized":false,"zoomed":false},"#,
            r#"{"pane":4,"title":"","host":"","active":false,"minimized":true,"zoomed":true}"#,
            r#"],"isolated":2}"#
        ),
    );
    pinned(
        &ServerMessage::Panes {
            id: 8,
            panes: Vec::new(),
            isolated: 0,
            auto_mode: Vec::new(),
            boxed: Vec::new(),
        },
        r#"{"type":"panes","id":8,"panes":[],"isolated":0}"#,
    );
    // The panes in auto mode, only where there are some.
    pinned(
        &ServerMessage::Panes {
            id: 8,
            panes: Vec::new(),
            isolated: 0,
            auto_mode: vec![2],
            boxed: Vec::new(),
        },
        r#"{"type":"panes","id":8,"panes":[],"isolated":0,"auto_mode":[2]}"#,
    );
    // The word before the answer, for a call that asked for it.
    pinned(
        &ServerMessage::Asking {
            id: 8,
            pane: Some(2),
        },
        r#"{"type":"asking","id":8,"pane":2}"#,
    );
    pinned(
        &ServerMessage::Asking { id: 8, pane: None },
        r#"{"type":"asking","id":8}"#,
    );
    pinned(
        &ClientMessage::CallWithNotice {
            id: 8,
            tool: Tool::ListPanes {},
        },
        r#"{"type":"call_with_notice","id":8,"tool":{"type":"list_panes"}}"#,
    );
    pinned(
        &ServerMessage::Content {
            id: 7,
            pane: 3,
            text: "$ ls\nCargo.toml".into(),
            complete: true,
            marker: None,
            blanked: 0,
        },
        r#"{"type":"content","id":7,"pane":3,"text":"$ ls\nCargo.toml","complete":true}"#,
    );
    pinned(
        &ServerMessage::Content {
            id: 9,
            pane: 3,
            text: String::new(),
            complete: false,
            marker: None,
            blanked: 0,
        },
        r#"{"type":"content","id":9,"pane":3,"text":"","complete":false}"#,
    );
    // With the marker to read on from.
    pinned(
        &ServerMessage::Content {
            id: 9,
            pane: 3,
            text: "b".into(),
            complete: false,
            marker: Some(17),
            blanked: 0,
        },
        r#"{"type":"content","id":9,"pane":3,"text":"b","complete":false,"marker":17}"#,
    );
    pinned(
        &ServerMessage::Opened {
            id: 7,
            pane: 9,
            auto_mode: false,
            boxed: false,
        },
        r#"{"type":"opened","id":7,"pane":9}"#,
    );
    pinned(
        &ServerMessage::Opened {
            id: 7,
            pane: 9,
            auto_mode: true,
            boxed: false,
        },
        r#"{"type":"opened","id":7,"pane":9,"auto_mode":true}"#,
    );
    pinned(
        &ServerMessage::Refused {
            id: Some(7),
            code: RefusalCode::Level,
            message: "level 3 is off".into(),
            level: Some(Level::Write),
        },
        r#"{"type":"refused","id":7,"code":"level","message":"level 3 is off","level":3}"#,
    );
    // A refusal without a level leaves it out, as before.
    pinned(
        &ServerMessage::Refused {
            id: Some(7),
            code: RefusalCode::Busy,
            message: "m".into(),
            level: None,
        },
        r#"{"type":"refused","id":7,"code":"busy","message":"m"}"#,
    );
    pinned(
        &ServerMessage::Refused {
            id: None,
            code: RefusalCode::Disabled,
            message: "switched off".into(),
            level: None,
        },
        r#"{"type":"refused","id":null,"code":"disabled","message":"switched off"}"#,
    );
}

#[test]
fn a_refusal_that_belongs_to_no_call_may_leave_the_id_out() {
    assert_eq!(
        serde_json::from_str::<ServerMessage>(r#"{"type":"refused","code":"busy","message":"m"}"#)
            .unwrap(),
        ServerMessage::Refused {
            id: None,
            code: RefusalCode::Busy,
            message: "m".into(),
            level: None,
        }
    );
}

#[test]
fn the_words_of_the_small_types() {
    pinned(&RefusalCode::Disabled, r#""disabled""#);
    pinned(&RefusalCode::Level, r#""level""#);
    pinned(&RefusalCode::Isolated, r#""isolated""#);
    pinned(&RefusalCode::UnknownPane, r#""unknown_pane""#);
    pinned(&RefusalCode::NotConfirmed, r#""not_confirmed""#);
    pinned(&RefusalCode::Invalid, r#""invalid""#);
    pinned(&RefusalCode::Busy, r#""busy""#);
    pinned(&RefusalCode::Protocol, r#""protocol""#);
    pinned(&RefusalCode::Barred, r#""barred""#);
    pinned(&RefusalCode::Locked, r#""locked""#);
    pinned(&RefusalCode::Key, r#""key""#);
    pinned(&RefusalCode::Asked, r#""asked""#);
    pinned(&RefusalCode::RateLimited, r#""rate_limited""#);
    pinned(&Side::Right, r#""right""#);
    pinned(&Side::Below, r#""below""#);
    pinned(&ReadWhat::Screen, r#""screen""#);
    pinned(&ReadWhat::Scrollback, r#""scrollback""#);
    pinned(&ReadWhat::LastOutput, r#""last_output""#);
    refused::<RefusalCode>(r#""forbidden""#);
    refused::<RefusalCode>(r#""Level""#);
    refused::<Side>(r#""left""#);
    refused::<ReadWhat>(r#""all""#);
}

#[test]
fn a_pane_as_a_client_is_told_about_it() {
    pinned(
        &PaneInfo {
            pane: 12,
            title: "claude — mimir-rs".into(),
            host: "build.example".into(),
            active: false,
            minimized: false,
            zoomed: true,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        },
        concat!(
            r#"{"pane":12,"title":"claude — mimir-rs","host":"build.example","#,
            r#""active":false,"minimized":false,"zoomed":true}"#
        ),
    );
    refused::<PaneInfo>(r#"{"pane":12,"title":"t","host":"h","active":false,"minimized":false}"#);
}

#[test]
fn a_pane_says_its_agent_its_tmux_and_its_folder_in_fixed_words() {
    pinned(
        &PaneInfo {
            pane: 3,
            title: "claude".into(),
            host: "pi".into(),
            active: false,
            minimized: false,
            zoomed: false,
            name: None,
            agent: Some(AgentStatus {
                kind: AgentKind::ClaudeCode,
                state: AgentState::Waiting,
                waits_for: Some(WaitsFor::Permission),
                subagents: 2,
                from_hooks: true,
            }),
            tmux: true,
            folder: Some(FOLDER.into()),
            simple_commands_unasked: false,
        },
        concat!(
            r#"{"pane":3,"title":"claude","host":"pi","#,
            r#""active":false,"minimized":false,"zoomed":false,"#,
            r#""agent":{"kind":"claude_code","state":"waiting","waits_for":"permission","#,
            r#""subagents":2,"from_hooks":true},"#,
            r#""tmux":true,"folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa"}"#
        ),
    );
    // An agent whose state is not known says no more than that: what it
    // waits for and its subagents are left out, from_hooks stays.
    pinned(
        &AgentStatus {
            kind: AgentKind::OpenCode,
            state: AgentState::Unknown,
            waits_for: None,
            subagents: 0,
            from_hooks: false,
        },
        r#"{"kind":"open_code","state":"unknown","from_hooks":false}"#,
    );
    for state in ["working", "done"] {
        let wire = format!(r#"{{"kind":"claude_code","state":"{state}","from_hooks":false}}"#);
        assert!(serde_json::from_str::<AgentStatus>(&wire).is_ok(), "{wire}");
    }
    // Nothing of the session, and no word of the window.
    refused::<AgentStatus>(
        r#"{"kind":"claude_code","state":"working","from_hooks":true,"directory":"/home/u"}"#,
    );
    refused::<AgentStatus>(
        r#"{"kind":"claude_code","state":"working","from_hooks":true,"tool":"Bash"}"#,
    );
    refused::<AgentStatus>(r#"{"kind":"claude_code","state":"arbeitet","from_hooks":true}"#);
    refused::<AgentStatus>(r#"{"kind":"claude_code","state":"working"}"#);
    refused::<PaneInfo>(concat!(
        r#"{"pane":1,"title":"t","host":"h","active":true,"minimized":false,"zoomed":false,"#,
        r#""tags":"CC working"}"#
    ));
}

#[test]
fn a_wait_names_its_pane_its_condition_and_its_time_and_nothing_else() {
    // Without until it waits for a change.
    pinned(
        &Tool::WaitFor {
            pane: 2,
            until: None,
            timeout_ms: 1000,
        },
        r#"{"type":"wait_for","pane":2,"timeout_ms":1000}"#,
    );
    let words: Vec<&str> = WaitUntil::ALL.iter().map(|until| until.word()).collect();
    assert_eq!(words, ["change", "working", "waiting", "done"]);
    for until in WaitUntil::ALL {
        pinned(&until, &format!("\"{}\"", until.word()));
    }
    assert_eq!(MAX_WAIT_MS, 240_000);
    refused::<Tool>(r#"{"type":"wait_for","pane":2}"#);
    refused::<Tool>(r#"{"type":"wait_for","timeout_ms":5}"#);
    refused::<Tool>(r#"{"type":"wait_for","pane":2,"timeout_ms":5,"until":"unknown"}"#);
    refused::<Tool>(r#"{"type":"wait_for","pane":2,"timeout_ms":-5}"#);
    refused::<Tool>(r#"{"type":"wait_for","pane":2,"timeout_ms":5,"poll_ms":1}"#);

    // The answer: whether it was met, and the agent as list_panes says.
    pinned(
        &ServerMessage::Waited {
            id: 7,
            pane: 2,
            met: true,
            agent: Some(AgentStatus {
                kind: AgentKind::ClaudeCode,
                state: AgentState::Done,
                waits_for: None,
                subagents: 0,
                from_hooks: true,
            }),
        },
        concat!(
            r#"{"type":"waited","id":7,"pane":2,"met":true,"#,
            r#""agent":{"kind":"claude_code","state":"done","from_hooks":true}}"#
        ),
    );
    pinned(
        &ServerMessage::Waited {
            id: 8,
            pane: 2,
            met: false,
            agent: None,
        },
        r#"{"type":"waited","id":8,"pane":2,"met":false}"#,
    );
    refused::<ServerMessage>(r#"{"type":"waited","id":8,"pane":2,"met":false,"text":"x"}"#);
}

#[test]
fn unknown_fields_are_refused() {
    refused::<Tool>(r#"{"type":"list_panes","all":true}"#);
    refused::<Tool>(r#"{"type":"focus_pane","pane":1,"force":true}"#);
    refused::<Tool>(r#"{"type":"read_pane","pane":1,"what":"screen","isolated":true}"#);
    refused::<Tool>(r#"{"type":"read_pane","pane":1,"what":"screen","lines":-1}"#);
    refused::<Tool>(r#"{"type":"read_pane","pane":1,"what":"screen","since":"x"}"#);
    refused::<Tool>(r#"{"type":"write_text","pane":1,"text":"x","confirmed":true}"#);
    refused::<Tool>(r#"{"type":"open_pane","command":["sh"]}"#);
    refused::<ClientMessage>(
        r#"{"type":"hello","protocol":1,"role":"mcp","name":"x","token":"y"}"#,
    );
    refused::<ClientMessage>(
        r#"{"type":"call","id":1,"tool":{"type":"list_panes"},"confirmed":true}"#,
    );
    refused::<ClientMessage>(
        r#"{"type":"call","id":1,"tool":{"type":"send_enter","pane":1,"confirmed":true}}"#,
    );
    refused::<ServerMessage>(r#"{"type":"done","id":1,"note":"x"}"#);
    refused::<ServerMessage>(r#"{"type":"opened","id":1,"pane":2,"title":"x"}"#);
    refused::<ServerMessage>(concat!(
        r#"{"type":"welcome","protocol":1,"guide":"g","#,
        r#""levels":{"read":true,"navigate":true,"write":false,"run":false,"admin":true}}"#
    ));
    refused::<Levels>(r#"{"read":true,"navigate":true,"write":false,"run":false,"admin":true}"#);
    refused::<PaneInfo>(concat!(
        r#"{"pane":1,"title":"t","host":"h","active":true,"minimized":false,"zoomed":false,"#,
        r#""directory":"/home/user"}"#
    ));
}

#[test]
fn unknown_tools_and_messages_are_refused() {
    refused::<Tool>(r#"{"type":"format_disk"}"#);
    refused::<Tool>(r#"{"type":"exec_command","pane":1,"command":"ls"}"#);
    refused::<Tool>(r#"{"type":"run_command","pane":1,"command":"ls","enter":false}"#);
    refused::<Tool>(r#"{"type":"run_command","pane":1}"#);
    refused::<Tool>(r#"{"type":"set_isolated","pane":1,"isolated":false}"#);
    refused::<Tool>(r#"{"type":"ListPanes"}"#);
    refused::<Tool>(r#"{"type":"list-panes"}"#);
    refused::<ClientMessage>(r#"{"type":"call","id":1,"tool":{"type":"format_disk"}}"#);
    refused::<ClientMessage>(r#"{"type":"shutdown"}"#);
    refused::<ClientMessage>(r#"{"type":"done","id":1}"#);
    refused::<ServerMessage>(r#"{"type":"call","id":1,"tool":{"type":"list_panes"}}"#);
    refused::<ServerMessage>(r#"{"type":"error","code":"invalid","message":"m"}"#);
}

#[test]
fn a_missing_type_is_refused() {
    refused::<Tool>(r#"{"pane":1}"#);
    refused::<Tool>(r#"{}"#);
    refused::<Tool>(r#"{"Type":"list_panes"}"#);
    refused::<ClientMessage>(r#"{"id":1,"tool":{"type":"list_panes"}}"#);
    refused::<ClientMessage>(r#"{"type":"call","id":1,"tool":{"pane":1}}"#);
    refused::<ClientMessage>(r#"{"protocol":1,"role":"mcp","name":"x"}"#);
    refused::<ServerMessage>(r#"{"id":1}"#);
    refused::<ServerMessage>(r#"{"id":1,"pane":2,"text":"t","complete":true}"#);
}

#[test]
fn missing_and_misshapen_fields_are_refused() {
    refused::<Tool>(r#"{"type":"focus_pane"}"#);
    refused::<Tool>(r#"{"type":"read_pane","pane":1}"#);
    refused::<Tool>(r#"{"type":"read_pane","what":"screen"}"#);
    refused::<Tool>(r#"{"type":"read_pane","pane":1,"what":"everything"}"#);
    refused::<Tool>(r#"{"type":"write_text","pane":1}"#);
    refused::<Tool>(r#"{"type":"write_text","pane":1,"text":7}"#);
    refused::<Tool>(r#"{"type":"write_text","pane":1,"text":null}"#);
    refused::<Tool>(r#"{"type":"focus_pane","pane":-1}"#);
    refused::<Tool>(r#"{"type":"focus_pane","pane":"1"}"#);
    refused::<Tool>(r#"{"type":"focus_pane","pane":1.5}"#);
    refused::<Tool>(r#"{"type":"focus_pane","pane":null}"#);
    refused::<Tool>(r#"{"type":"focus_pane","pane":18446744073709551616}"#);
    refused::<Tool>(r#"{"type":"open_pane","side":"left"}"#);
    refused::<Tool>(r#"{"type":"open_pane","beside":"1"}"#);
    refused::<Tool>(r#""list_panes""#);
    refused::<ClientMessage>(r#"{"type":"hello","role":"mcp","name":"x"}"#);
    refused::<ClientMessage>(r#"{"type":"hello","protocol":"1","role":"mcp","name":"x"}"#);
    refused::<ClientMessage>(r#"{"type":"hello","protocol":-1,"role":"mcp","name":"x"}"#);
    refused::<ClientMessage>(r#"{"type":"call","tool":{"type":"list_panes"}}"#);
    refused::<ClientMessage>(r#"{"type":"call","id":-1,"tool":{"type":"list_panes"}}"#);
    refused::<ClientMessage>(r#"{"type":"call","id":1}"#);
    refused::<ClientMessage>(r#"{"type":"call","id":1,"tool":"list_panes"}"#);
    refused::<ServerMessage>(r#"{"type":"done"}"#);
    refused::<ServerMessage>(r#"{"type":"refused","id":1,"code":"forbidden","message":"m"}"#);
    refused::<ServerMessage>(r#"{"type":"refused","id":1,"code":"level"}"#);
    refused::<ServerMessage>(r#"{"type":"content","id":1,"pane":2,"text":"t"}"#);
    refused::<ServerMessage>(r#"{"type":"panes","id":1,"panes":[],"isolated":-1}"#);
    refused::<Levels>(r#"{"read":true,"navigate":true,"write":false}"#);
    refused::<Levels>(r#"{"read":1,"navigate":1,"write":0,"run":0}"#);
}

#[test]
fn a_message_is_one_line_whatever_its_text() {
    let content = ServerMessage::Content {
        id: 1,
        pane: 2,
        text: "a\nb\r\nc\u{2028}d\u{85}e\u{0}f".into(),
        blanked: 0,
        complete: true,
        marker: None,
    };
    let call = ClientMessage::Call {
        id: 1,
        tool: write("a\nb\rc"),
    };

    let content_line = serde_json::to_string(&content).unwrap();
    let call_line = serde_json::to_string(&call).unwrap();

    for line in [&content_line, &call_line] {
        assert!(!line.contains('\n'), "{line:?}");
        assert!(!line.contains('\r'), "{line:?}");
    }
    assert_eq!(
        serde_json::from_str::<ServerMessage>(&content_line).unwrap(),
        content
    );
    assert_eq!(
        serde_json::from_str::<ClientMessage>(&call_line).unwrap(),
        call
    );
}

#[test]
fn the_tools_for_ssh_touch_no_pane_and_answer_with_profiles_or_a_pane() {
    use mimir_proto::control::ProfileInfo;
    let connect = Tool::ConnectProfile {
        profile: "0123456789abcdef0123456789abcdef".to_owned(),
        name: None,
    };
    assert_eq!(Tool::ListProfiles {}.pane(), None);
    assert_eq!(connect.pane(), None);
    // The list names each profile by its id and by what it is called.
    // Nothing of how it logs in is in it.
    let answer = ServerMessage::Profiles {
        id: 7,
        profiles: vec![ProfileInfo {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            name: "Build box".to_owned(),
            purpose: None,
            hops: 0,
        }],
    };
    let line = serde_json::to_string(&answer).unwrap();
    assert_eq!(
        line,
        r#"{"type":"profiles","id":7,"profiles":[{"profile":"0123456789abcdef0123456789abcdef","name":"Build box"}]}"#
    );
    assert_eq!(
        serde_json::from_str::<ServerMessage>(&line).unwrap(),
        answer
    );
    // A field that does not belong is refused, here as everywhere.
    assert!(serde_json::from_str::<Tool>(
        r#"{"type":"connect_profile","profile":"x","password":"y"}"#
    )
    .is_err());
    assert!(serde_json::from_str::<Tool>(r#"{"type":"list_profiles","all":true}"#).is_err());
}

/// Review of the patch for chains, S5: a client is told how many jump hosts
/// a profile goes through and none of their names. Fails where the names
/// come back as a field of the message.
#[test]
fn the_list_of_profiles_says_how_many_jump_hosts_there_are_and_names_none() {
    use mimir_proto::control::ProfileInfo;
    let answer = ServerMessage::Profiles {
        id: 7,
        profiles: vec![ProfileInfo {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            name: "Build box".to_owned(),
            purpose: None,
            hops: 2,
        }],
    };
    pinned(
        &answer,
        r#"{"type":"profiles","id":7,"profiles":[{"profile":"0123456789abcdef0123456789abcdef","name":"Build box","hops":2}]}"#,
    );
    // The names are no field a message can carry.
    let named = r#"{"type":"profiles","id":7,"profiles":[{"profile":"0123456789abcdef0123456789abcdef","name":"Build box","via":["bastion.example"]}]}"#;
    assert!(serde_json::from_str::<ServerMessage>(named).is_err());
}

#[test]
fn the_list_of_profiles_says_what_a_profile_is_for_where_the_user_chose_it() {
    use mimir_proto::control::ProfileInfo;
    use mimir_proto::ssh::SshPurpose;
    let answer = ServerMessage::Profiles {
        id: 7,
        profiles: vec![
            ProfileInfo {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                name: "Build box".to_owned(),
                purpose: Some(SshPurpose::AgentHost),
                hops: 0,
            },
            ProfileInfo {
                profile: "fedcba9876543210fedcba9876543210".to_owned(),
                name: "Mail".to_owned(),
                purpose: Some(SshPurpose::Server),
                hops: 0,
            },
            ProfileInfo {
                profile: "00112233445566778899aabbccddeeff".to_owned(),
                name: "Old".to_owned(),
                purpose: None,
                hops: 0,
            },
        ],
    };
    pinned(
        &answer,
        r#"{"type":"profiles","id":7,"profiles":[{"profile":"0123456789abcdef0123456789abcdef","name":"Build box","purpose":"agent_host"},{"profile":"fedcba9876543210fedcba9876543210","name":"Mail","purpose":"server"},{"profile":"00112233445566778899aabbccddeeff","name":"Old"}]}"#,
    );
    // Fixed words only.
    assert!(serde_json::from_str::<ServerMessage>(
        r#"{"type":"profiles","id":7,"profiles":[{"profile":"0123456789abcdef0123456789abcdef","name":"x","purpose":"maintenance"}]}"#
    )
    .is_err());
}

#[test]
fn the_answer_about_the_sessions_on_a_host_says_whether_the_host_could_be_asked() {
    let answer = ServerMessage::HostSessions {
        id: 7,
        connected: true,
        sessions: vec!["mimir-01234567-0123456789ab".to_owned()],
    };
    let line = serde_json::to_string(&answer).unwrap();
    assert_eq!(
        line,
        r#"{"type":"host_sessions","id":7,"connected":true,"sessions":["mimir-01234567-0123456789ab"]}"#
    );
    assert_eq!(
        serde_json::from_str::<ServerMessage>(&line).unwrap(),
        answer
    );
    // A field that does not belong is refused in the calls too.
    assert!(serde_json::from_str::<Tool>(
        r#"{"type":"end_host_session","profile":"x","session":"y","force":true}"#
    )
    .is_err());
}

// The tool for the agent of a pane.

/// What a client is told of an agent: which one, and where it works.
fn agent_info() -> AgentInfo {
    AgentInfo {
        kind: AgentKind::ClaudeCode,
        directory: Some("/home/u/proj".to_owned()),
    }
}

#[test]
fn the_agent_of_a_pane_is_asked_for_by_the_pane_and_by_nothing_else() {
    let tool = Tool::ReadAgent { pane: 3 };
    pinned(&tool, r#"{"type":"read_agent","pane":3}"#);
    assert_eq!(tool.name(), "read_agent");
    // It names a pane, so the core refuses it for an isolated one, and it
    // needs what reading the pane needs.
    assert_eq!(tool.pane(), Some(3));
    let read = Tool::ReadPane {
        pane: 3,
        what: ReadWhat::Screen,
        lines: None,
        since: None,
    };
    assert_eq!(tool.level(), read.level());
    assert_eq!(tool.level(), Level::Read);

    // Without the pane, with a pane that is no number, and with fields
    // that do not belong: which part, how much, what the client knows
    // already, a way around the isolation.
    refused::<Tool>(r#"{"type":"read_agent"}"#);
    refused::<Tool>(r#"{"type":"read_agent","pane":"3"}"#);
    refused::<Tool>(r#"{"type":"read_agent","pane":-1}"#);
    refused::<Tool>(r#"{"type":"read_agent","pane":3,"what":"session"}"#);
    refused::<Tool>(r#"{"type":"read_agent","pane":3,"turns":100}"#);
    refused::<Tool>(r#"{"type":"read_agent","pane":3,"known":null}"#);
    refused::<Tool>(r#"{"type":"read_agent","pane":3,"isolated":false}"#);
}

#[test]
fn the_answer_about_an_agent_says_which_it_is_and_where_it_works() {
    pinned(
        &ServerMessage::Agent {
            id: 7,
            pane: 3,
            known: true,
            agent: Some(agent_info()),
        },
        concat!(
            r#"{"type":"agent","id":7,"pane":3,"known":true,"#,
            r#""agent":{"kind":"claude_code","directory":"/home/u/proj"}}"#
        ),
    );
    // The directory is left out where the host does not tell it.
    pinned(
        &ServerMessage::Agent {
            id: 7,
            pane: 3,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::OpenCode,
                directory: None,
            }),
        },
        r#"{"type":"agent","id":7,"pane":3,"known":true,"agent":{"kind":"open_code"}}"#,
    );
    // No agent Mimir knows runs in the pane: that and nothing else.
    let none = ServerMessage::Agent {
        id: 7,
        pane: 3,
        known: true,
        agent: None,
    };
    pinned(&none, r#"{"type":"agent","id":7,"pane":3,"known":true}"#);
    // Mimir cannot tell what runs in the pane: an answer that says so,
    // not a refusal.
    pinned(
        &ServerMessage::Agent {
            id: 8,
            pane: 3,
            known: false,
            agent: None,
        },
        r#"{"type":"agent","id":8,"pane":3,"known":false}"#,
    );
    // Said aloud, "none" reads the same as left out.
    assert_eq!(
        serde_json::from_str::<ServerMessage>(
            r#"{"type":"agent","id":7,"pane":3,"known":true,"agent":null}"#
        )
        .unwrap(),
        none
    );
}

#[test]
fn the_words_for_agents() {
    pinned(&AgentKind::ClaudeCode, r#""claude_code""#);
    pinned(&AgentKind::OpenCode, r#""open_code""#);
    refused::<AgentKind>(r#""codex""#);
    refused::<AgentKind>(r#""ClaudeCode""#);
}

#[test]
fn an_answer_about_an_agent_has_no_place_for_anything_out_of_its_session() {
    // Which session belongs to a pane cannot be told for certain, so the
    // interface has no field for what a session says: not what the agent
    // does, not what it answered, not what was typed to it, not how much
    // there is, not the file. A message that carries one is no message.
    for field in [
        r#""state":"waiting""#,
        r#""session":{}"#,
        r#""session":null"#,
        r#""last_answer":"a""#,
        r#""last_prompt":"p""#,
        r#""turns":3"#,
        r#""damaged":0"#,
        r#""file":"session.jsonl""#,
    ] {
        // In the agent, in the agent inside its message, and in the
        // message beside it.
        let agent = format!(r#"{{"kind":"claude_code",{field}}}"#);
        refused::<AgentInfo>(&agent);
        refused::<ServerMessage>(&format!(
            r#"{{"type":"agent","id":1,"pane":2,"known":true,"agent":{agent}}}"#
        ));
        refused::<ServerMessage>(&format!(
            r#"{{"type":"agent","id":1,"pane":2,"known":true,{field}}}"#
        ));
    }
    // And what is written holds two things of an agent and no third.
    let written = serde_json::to_value(agent_info()).unwrap();
    let mut names: Vec<&str> = written
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["directory", "kind"]);
}

#[test]
fn an_answer_about_an_agent_takes_no_field_that_does_not_belong() {
    // The answer itself.
    refused::<ServerMessage>(r#"{"type":"agent","id":1,"pane":2}"#);
    refused::<ServerMessage>(r#"{"type":"agent","id":1,"known":true}"#);
    refused::<ServerMessage>(r#"{"type":"agent","pane":2,"known":true}"#);
    refused::<ServerMessage>(r#"{"type":"agent","id":1,"pane":2,"known":"yes"}"#);
    refused::<ServerMessage>(r#"{"type":"agent","id":1,"pane":2,"known":true,"text":"x"}"#);
    // The agent in it.
    refused::<AgentInfo>(r#"{"kind":"claude_code","pid":4711}"#);
    refused::<AgentInfo>(r#"{"kind":"codex"}"#);
    refused::<AgentInfo>(r#"{"directory":"/home/u/proj"}"#);
    refused::<AgentInfo>(r#"{"kind":"claude_code","directory":7}"#);
    refused::<AgentInfo>(r#"{}"#);
}

#[test]
fn the_longest_answer_about_an_agent_fits_a_line_many_times() {
    assert_eq!(MAX_AGENT_DIRECTORY, 4096);

    // The longest directory, made of a character that is written with two
    // bytes on the wire.
    let answer = ServerMessage::Agent {
        id: u64::MAX,
        pane: u64::MAX,
        known: true,
        agent: Some(AgentInfo {
            kind: AgentKind::ClaudeCode,
            directory: Some("\"".repeat(MAX_AGENT_DIRECTORY)),
        }),
    };

    let line = serde_json::to_string(&answer).unwrap();

    assert!(line.len() < MAX_LINE / 8, "{}", line.len());
    assert!(!line.contains('\n'));
    assert_eq!(
        serde_json::from_str::<ServerMessage>(&line).unwrap(),
        answer
    );
}

#[test]
fn every_key_on_the_wire_in_snake_case() {
    let wire = [
        (NamedKey::Up, "up"),
        (NamedKey::Down, "down"),
        (NamedKey::Left, "left"),
        (NamedKey::Right, "right"),
        (NamedKey::Home, "home"),
        (NamedKey::End, "end"),
        (NamedKey::PageUp, "page_up"),
        (NamedKey::PageDown, "page_down"),
        (NamedKey::Tab, "tab"),
        (NamedKey::ShiftTab, "shift_tab"),
        (NamedKey::Backspace, "backspace"),
        (NamedKey::Delete, "delete"),
        (NamedKey::Escape, "escape"),
        (NamedKey::CtrlC, "ctrl_c"),
        (NamedKey::CtrlD, "ctrl_d"),
    ];
    // The list is closed: this table holds every key, once.
    assert_eq!(wire.len(), NamedKey::ALL.len());
    for (index, (named, word)) in wire.iter().enumerate() {
        assert_eq!(NamedKey::ALL[index], *named);
        assert_eq!(NamedKey::NAMES[index], *word);
        assert_eq!(named.name(), *word);
        pinned(
            &Tool::SendKey {
                pane: 2,
                key: *named,
            },
            &format!(r#"{{"type":"send_key","pane":2,"key":"{word}"}}"#),
        );
    }
}

#[test]
fn a_key_that_is_none_is_not_understood() {
    for wrong in [
        r#"{"type":"send_key","pane":1,"key":"enter"}"#,
        r#"{"type":"send_key","pane":1,"key":"f5"}"#,
        r#"{"type":"send_key","pane":1,"key":"a"}"#,
        r#"{"type":"send_key","pane":1,"key":"Up"}"#,
        r#"{"type":"send_key","pane":1,"key":"PageUp"}"#,
        r#"{"type":"send_key","pane":1,"key":"pageup"}"#,
        r#"{"type":"send_key","pane":1,"key":"ctrl_z"}"#,
        r#"{"type":"send_key","pane":1,"key":" up"}"#,
        r#"{"type":"send_key","pane":1,"key":""}"#,
        r#"{"type":"send_key","pane":1,"key":null}"#,
        r#"{"type":"send_key","pane":1,"key":3}"#,
        r#"{"type":"send_key","pane":1,"key":["up"]}"#,
        r#"{"type":"send_key","pane":1}"#,
        r#"{"type":"send_key","key":"up"}"#,
        r#"{"type":"send_key","pane":1,"key":"up","text":"x"}"#,
    ] {
        refused::<Tool>(wrong);
    }
    // Inside a call of a client it is no better.
    refused::<ClientMessage>(
        r#"{"type":"call","id":1,"tool":{"type":"send_key","pane":1,"key":"enter"}}"#,
    );
}

#[test]
fn a_key_names_its_pane_and_its_level_follows_from_it() {
    for named in NamedKey::ALL {
        let tool = key(named);
        assert_eq!(tool.pane(), Some(1));
        assert_eq!(tool.level(), named.level());
        assert_eq!(tool.name(), "send_key");
    }
    // Exactly these three trigger, abort or end something.
    let running: Vec<&str> = NamedKey::ALL
        .into_iter()
        .filter(|named| named.level() == Level::Run)
        .map(NamedKey::name)
        .collect();
    assert_eq!(running, ["escape", "ctrl_c", "ctrl_d"]);
}

#[test]
fn a_reference_is_named_by_pane_kind_and_number_and_by_nothing_else() {
    for (kind, word) in [
        (ReferenceKind::MergeRequest, "merge_request"),
        (ReferenceKind::PullRequest, "pull_request"),
        (ReferenceKind::Issue, "issue"),
    ] {
        let tool = Tool::OpenReference {
            pane: 3,
            kind,
            number: 17,
        };
        pinned(
            &tool,
            &format!(r#"{{"type":"open_reference","pane":3,"kind":"{word}","number":17}}"#),
        );
        assert_eq!(kind.word(), word);
        assert_eq!(tool.name(), "open_reference");
        // It names a pane, so the core refuses it for an isolated one.
        assert_eq!(tool.pane(), Some(3));
        assert_eq!(tool.level(), Level::Navigate);
    }
    assert_eq!(ReferenceKind::ALL.len(), 3);

    // No address of the client's own can ride along, and nothing may be
    // missing or of another form.
    refused::<Tool>(r#"{"type":"open_reference","pane":3,"kind":"issue"}"#);
    refused::<Tool>(r#"{"type":"open_reference","pane":3,"number":1}"#);
    refused::<Tool>(r#"{"type":"open_reference","kind":"issue","number":1}"#);
    refused::<Tool>(r#"{"type":"open_reference","pane":3,"kind":"commit","number":1}"#);
    refused::<Tool>(r#"{"type":"open_reference","pane":3,"kind":"issue","number":"1"}"#);
    refused::<Tool>(r#"{"type":"open_reference","pane":3,"kind":"issue","number":-1}"#);
    refused::<Tool>(
        r#"{"type":"open_reference","pane":3,"kind":"issue","number":1,"url":"https://x.example/"}"#,
    );
    refused::<Tool>(
        r#"{"type":"open_reference","pane":3,"kind":"issue","number":1,"host":"x.example"}"#,
    );
}

#[test]
fn a_link_is_named_by_its_address_and_by_nothing_else() {
    let tool = Tool::OpenLink {
        url: "https://example.org/a?b=1#c".to_owned(),
    };
    pinned(
        &tool,
        r#"{"type":"open_link","url":"https://example.org/a?b=1#c"}"#,
    );
    assert_eq!(tool.name(), "open_link");
    // It names no pane: the gate looks at the address.
    assert_eq!(tool.pane(), None);
    assert_eq!(tool.level(), Level::Navigate);

    refused::<Tool>(r#"{"type":"open_link"}"#);
    refused::<Tool>(r#"{"type":"open_link","url":3}"#);
    refused::<Tool>(r#"{"type":"open_link","url":null}"#);
    refused::<Tool>(r#"{"type":"open_link","url":"https://example.org/","pane":3}"#);
    refused::<Tool>(r#"{"type":"open_link","url":"https://example.org/","confirmed":true}"#);
}

#[test]
fn a_pane_the_user_named_carries_its_name_beside_the_title() {
    pinned(
        &PaneInfo {
            pane: 2,
            title: "vim notes.txt".into(),
            host: "pi".into(),
            active: true,
            minimized: false,
            zoomed: false,
            name: Some("build".into()),
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        },
        concat!(
            r#"{"pane":2,"title":"vim notes.txt","host":"pi","#,
            r#""active":true,"minimized":false,"zoomed":false,"name":"build"}"#
        ),
    );
    // A name is a text and nothing else; null is no name.
    let read: PaneInfo = serde_json::from_str(concat!(
        r#"{"pane":2,"title":"t","host":"h","active":true,"minimized":false,"#,
        r#""zoomed":false,"name":null}"#
    ))
    .unwrap();
    assert_eq!(read.name, None);
    refused::<PaneInfo>(concat!(
        r#"{"pane":2,"title":"t","host":"h","active":true,"minimized":false,"#,
        r#""zoomed":false,"name":7}"#
    ));
    refused::<PaneInfo>(concat!(
        r#"{"pane":2,"title":"t","host":"h","active":true,"minimized":false,"#,
        r#""zoomed":false,"name":["build"]}"#
    ));
}

#[test]
fn only_name_pane_and_open_pane_set_the_name_of_a_pane() {
    // Since 21 December 2026: `name_pane`, asked every time, and a name
    // given when a pane is opened. No other tool and no other form.
    // `rename_folder` names a folder, not a pane.
    let naming: Vec<&str> = Tool::NAMES
        .into_iter()
        .filter(|name| name.contains("name") && name.contains("pane"))
        .collect();
    assert_eq!(naming, ["name_pane"]);
    assert_eq!(
        serde_json::from_str::<Tool>(r#"{"type":"name_pane","pane":1,"name":"build"}"#).unwrap(),
        Tool::NamePane {
            pane: 1,
            name: "build".to_owned()
        }
    );
    refused::<Tool>(r#"{"type":"rename_pane","pane":1,"name":"build"}"#);
    refused::<Tool>(r#"{"type":"focus_pane","pane":1,"name":"build"}"#);
}

#[test]
fn who_waits_on_the_wire() {
    pinned(
        &ServerMessage::Inbox {
            id: 7,
            waiting: vec![
                WaitingInfo {
                    pane: 3,
                    agent: AgentKind::ClaudeCode,
                    host: "pi".into(),
                },
                WaitingInfo {
                    pane: 1,
                    agent: AgentKind::OpenCode,
                    host: "build.example".into(),
                },
            ],
        },
        concat!(
            r#"{"type":"inbox","id":7,"waiting":["#,
            r#"{"pane":3,"agent":"claude_code","host":"pi"},"#,
            r#"{"pane":1,"agent":"open_code","host":"build.example"}]}"#
        ),
    );
    pinned(
        &ServerMessage::Inbox {
            id: 8,
            waiting: Vec::new(),
        },
        r#"{"type":"inbox","id":8,"waiting":[]}"#,
    );
    // Nothing of a session has a place in it: no tool, no command, no
    // directory, no text.
    for extra in [
        r#""tool":"Bash""#,
        r#""command":"rm -rf /""#,
        r#""directory":"/home/u""#,
        r#""text":"hello""#,
    ] {
        refused::<WaitingInfo>(&format!(
            r#"{{"pane":3,"agent":"claude_code","host":"pi",{extra}}}"#
        ));
    }
    refused::<WaitingInfo>(r#"{"pane":3,"agent":"codex","host":"pi"}"#);
    refused::<WaitingInfo>(r#"{"pane":3,"agent":"claude_code"}"#);
    refused::<ServerMessage>(r#"{"type":"inbox","id":8,"waiting":[],"isolated":1}"#);
    refused::<ServerMessage>(r#"{"type":"inbox","id":8}"#);
}

#[test]
fn the_tools_for_the_inbox_and_the_agent_panel_take_nothing_more() {
    for wrong in [
        r#"{"type":"read_inbox","pane":1}"#,
        r#"{"type":"read_inbox","all":true}"#,
        r#"{"type":"show_inbox","pane":1}"#,
        r#"{"type":"show_inbox","focus":true}"#,
        r#"{"type":"hide_agent_panel","pane":1}"#,
        r#"{"type":"show_agent_panel"}"#,
        r#"{"type":"show_agent_panel","pane":"1"}"#,
        r#"{"type":"show_agent_panel","pane":-1}"#,
        r#"{"type":"show_agent_panel","pane":1,"focus":false}"#,
    ] {
        refused::<Tool>(wrong);
    }
}

#[test]
fn the_tools_for_the_overview_take_nothing_more() {
    // They show a page and nothing else: no view, no pane, no data asked.
    for wrong in [
        r#"{"type":"show_terminal_overview","pane":1}"#,
        r#"{"type":"show_terminal_overview","focus":true}"#,
        r#"{"type":"show_terminal_overview","view":"agents"}"#,
        r#"{"type":"show_agent_overview","pane":1}"#,
        r#"{"type":"show_agent_overview","rows":true}"#,
        r#"{"type":"show_overview"}"#,
    ] {
        refused::<Tool>(wrong);
    }
    assert_eq!(
        serde_json::from_str::<Tool>(r#"{"type":"show_agent_overview"}"#).unwrap(),
        Tool::ShowAgentOverview {}
    );
    assert_eq!(Tool::ShowTerminalOverview {}.level(), Level::Navigate);
    assert_eq!(Tool::ShowAgentOverview {}.pane(), None);
}

#[test]
fn a_pane_is_let_go_by_its_number_and_by_nothing_else() {
    let tool = Tool::DetachPane { pane: 3 };
    pinned(&tool, r#"{"type":"detach_pane","pane":3}"#);
    assert_eq!(tool.name(), "detach_pane");
    // It names a pane, so the core refuses it for an isolated one, and it
    // needs what minimising needs.
    assert_eq!(tool.pane(), Some(3));
    assert_eq!(tool.level(), Tool::MinimizePane { pane: 3 }.level());
    assert_eq!(tool.level(), Level::Navigate);

    refused::<Tool>(r#"{"type":"detach_pane"}"#);
    refused::<Tool>(r#"{"type":"detach_pane","pane":"3"}"#);
    refused::<Tool>(r#"{"type":"detach_pane","pane":-1}"#);
    refused::<Tool>(r#"{"type":"detach_pane","pane":3,"end":true}"#);
    refused::<Tool>(r#"{"type":"detach_pane","pane":3,"session":"s"}"#);
}

#[test]
fn a_text_size_is_a_number_of_pixels_and_nothing_else() {
    assert_eq!(TEXT_SIZES, [12, 14, 16, 18, 20]);
    for size in TEXT_SIZES {
        pinned(
            &Tool::SetTextSize { size },
            &format!(r#"{{"type":"set_text_size","size":{size}}}"#),
        );
    }
    // Any number of the form is read; which numbers are sizes is the
    // gate's to say, so that it refuses them in its own words.
    let read: Tool = serde_json::from_str(r#"{"type":"set_text_size","size":13}"#).unwrap();
    assert_eq!(read, Tool::SetTextSize { size: 13 });
    refused::<Tool>(r#"{"type":"set_text_size"}"#);
    refused::<Tool>(r#"{"type":"set_text_size","size":"16"}"#);
    refused::<Tool>(r#"{"type":"set_text_size","size":-14}"#);
    refused::<Tool>(r#"{"type":"set_text_size","size":14.5}"#);
    refused::<Tool>(r#"{"type":"set_text_size","size":4294967296}"#);
    refused::<Tool>(r#"{"type":"set_text_size","size":16,"pane":1}"#);
}

#[test]
fn a_folder_is_named_by_its_id_and_a_pane_leaves_it_without_one() {
    // Taking a pane out of its folder: the folder is left out, or null.
    let out = Tool::MoveToFolder {
        pane: 3,
        folder: None,
    };
    pinned(&out, r#"{"type":"move_to_folder","pane":3}"#);
    assert_eq!(
        serde_json::from_str::<Tool>(r#"{"type":"move_to_folder","pane":3,"folder":null}"#)
            .unwrap(),
        out
    );
    // Nothing more and nothing less than each tool names.
    refused::<Tool>(r#"{"type":"move_to_folder","folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa"}"#);
    refused::<Tool>(r#"{"type":"list_folders","pane":1}"#);
    refused::<Tool>(r#"{"type":"create_folder"}"#);
    refused::<Tool>(r#"{"type":"create_folder","name":"a","panes":[1]}"#);
    refused::<Tool>(r#"{"type":"remove_folder","folder":"x","close":true}"#);
    refused::<Tool>(r#"{"type":"rename_folder","folder":"x"}"#);
    refused::<Tool>(r#"{"type":"move_folder","folder":"x"}"#);
    refused::<Tool>(r#"{"type":"move_folder","folder":"x","up":"yes"}"#);
}

#[test]
fn the_folders_and_a_new_folder_on_the_wire() {
    pinned(
        &ServerMessage::Folders {
            id: 4,
            folders: vec![FolderInfo {
                folder: FOLDER.to_owned(),
                name: "mimir".to_owned(),
                panes: vec![1, 3],
            }],
        },
        concat!(
            r#"{"type":"folders","id":4,"folders":[{"folder":"#,
            r#""5f0c2a9e7b3d41c8a6e2f90b1d47c3aa","name":"mimir","panes":[1,3]}]}"#
        ),
    );
    pinned(
        &ServerMessage::FolderCreated {
            id: 5,
            folder: FOLDER.to_owned(),
        },
        r#"{"type":"folder_created","id":5,"folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa"}"#,
    );
    refused::<FolderInfo>(r#"{"folder":"a","name":"b","panes":[],"closed":true}"#);
    refused::<FolderInfo>(r#"{"folder":"a","name":"b"}"#);
}

// What a call changed, and what a client may do now (21 December 2026).

#[test]
fn a_done_names_what_changed_in_fixed_words_and_an_old_done_still_reads() {
    // Without a change the line is the one of before.
    pinned(
        &ServerMessage::Done {
            id: 7,
            changed: None,
        },
        r#"{"type":"done","id":7}"#,
    );
    pinned(
        &ServerMessage::Done {
            id: 7,
            changed: Some(Change::Zoomed { pane: 2, on: true }),
        },
        r#"{"type":"done","id":7,"changed":{"what":"zoomed","pane":2,"on":true}}"#,
    );
    pinned(
        &ServerMessage::Done {
            id: 8,
            changed: Some(Change::Nothing {}),
        },
        r#"{"type":"done","id":8,"changed":{"what":"nothing"}}"#,
    );
    pinned(
        &Change::TextWritten {
            pane: 1,
            bytes: 10,
            enter: false,
        },
        r#"{"what":"text_written","pane":1,"bytes":10}"#,
    );
    pinned(
        &Change::TextWritten {
            pane: 1,
            bytes: 10,
            enter: true,
        },
        r#"{"what":"text_written","pane":1,"bytes":10,"enter":true}"#,
    );
    pinned(
        &Change::KeySent {
            pane: 1,
            key: NamedKey::PageUp,
        },
        r#"{"what":"key_sent","pane":1,"key":"page_up"}"#,
    );
    pinned(
        &Change::PutInFolder {
            pane: 1,
            folder: FOLDER.to_owned(),
        },
        r#"{"what":"put_in_folder","pane":1,"folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa"}"#,
    );
    pinned(
        &Change::TextSize { size: 18 },
        r#"{"what":"text_size","size":18}"#,
    );
    pinned(&Change::LinkOpened {}, r#"{"what":"link_opened"}"#);
    // Nothing that is not a field of the change, and no word that is none.
    refused::<Change>(r#"{"what":"focused","pane":1,"text":"ls"}"#);
    refused::<Change>(r#"{"what":"wrote","pane":1}"#);
    refused::<ServerMessage>(r#"{"type":"done","id":7,"changed":{"what":"nothing","name":"x"}}"#);
}

#[test]
fn a_change_belongs_only_to_the_call_it_answers() {
    let focus = Tool::FocusPane { pane: 3 };
    assert!(Change::Focused { pane: 3 }.belongs_to(&focus));
    assert!(!Change::Focused { pane: 4 }.belongs_to(&focus));
    assert!(!Change::Minimized { pane: 3 }.belongs_to(&focus));
    assert!(Change::Nothing {}.belongs_to(&Tool::MinimizePane { pane: 3 }));
    // Nothing is no answer to a call that writes, runs or closes.
    for tool in [
        write("ls"),
        Tool::SendEnter { pane: 1 },
        Tool::ClosePane { pane: 1 },
        Tool::RunCommand {
            pane: 1,
            command: "ls".into(),
        },
    ] {
        assert!(!Change::Nothing {}.belongs_to(&tool), "{tool:?}");
    }
    // An Enter is told only of a text that had one.
    let with_enter = Change::TextWritten {
        pane: 1,
        bytes: 3,
        enter: true,
    };
    assert!(with_enter.belongs_to(&write("ls\r")));
    assert!(!with_enter.belongs_to(&write("lsa")));
    assert_eq!(
        with_enter.sentence(),
        "3 bytes went into pane 1, Enter included: do not send it again."
    );
    // The bytes are those of the text, the key the one sent.
    assert!(Change::TextWritten {
        pane: 1,
        bytes: 2,
        enter: false
    }
    .belongs_to(&write("ls")));
    assert!(!Change::TextWritten {
        pane: 1,
        bytes: 3,
        enter: false
    }
    .belongs_to(&write("ls")));
    let key = Tool::SendKey {
        pane: 1,
        key: NamedKey::Up,
    };
    assert!(Change::KeySent {
        pane: 1,
        key: NamedKey::Up
    }
    .belongs_to(&key));
    assert!(!Change::KeySent {
        pane: 1,
        key: NamedKey::Down
    }
    .belongs_to(&key));
    // A name given or taken, the folder that was named.
    let naming = |name: &str| Tool::NamePane {
        pane: 2,
        name: name.to_owned(),
    };
    assert!(Change::Named { pane: 2 }.belongs_to(&naming("db")));
    assert!(!Change::Named { pane: 2 }.belongs_to(&naming("")));
    assert!(Change::Unnamed { pane: 2 }.belongs_to(&naming("")));
    let into = Tool::MoveToFolder {
        pane: 1,
        folder: Some(FOLDER.to_owned()),
    };
    assert!(Change::PutInFolder {
        pane: 1,
        folder: FOLDER.to_owned()
    }
    .belongs_to(&into));
    assert!(!Change::PutInFolder {
        pane: 1,
        folder: "0".repeat(32)
    }
    .belongs_to(&into));
    assert!(!Change::TakenOutOfFolder { pane: 1 }.belongs_to(&into));
    assert!(Change::TextSize { size: 18 }.belongs_to(&Tool::SetTextSize { size: 18 }));
    assert!(!Change::TextSize { size: 20 }.belongs_to(&Tool::SetTextSize { size: 18 }));
    // A tool that answers otherwise takes no change at all.
    assert!(!Change::Nothing {}.belongs_to(&Tool::ListPanes {}));
    assert!(!Change::Nothing {}.belongs_to(&Tool::CurrentAccess {}));
}

#[test]
fn the_sentence_of_a_change_is_fixed_words_and_numbers() {
    assert_eq!(
        Change::Nothing {}.sentence(),
        "Nothing changed: it was so already."
    );
    assert_eq!(
        Change::TextWritten {
            pane: 1,
            bytes: 10,
            enter: false
        }
        .sentence(),
        "10 bytes of text went into pane 1, without Enter."
    );
    assert!(Change::Zoomed { pane: 2, on: false }
        .sentence()
        .contains("no longer"));
}

#[test]
fn the_answer_of_current_access_has_its_form() {
    pinned(
        &ServerMessage::Access {
            id: 4,
            levels: Levels::default(),
            tools: vec![ToolAccess {
                tool: "list_panes".into(),
                level: Level::Read,
                allowed: true,
                asks: false,
            }],
            simple_commands_unasked: Vec::new(),
            auto_mode: Vec::new(),
        },
        r#"{"type":"access","id":4,"levels":{"read":true,"navigate":true,"write":false,"run":false},"tools":[{"tool":"list_panes","level":1,"allowed":true,"asks":false}]}"#,
    );
    // The panes where the user lets simple commands run unasked, only
    // where there are some (21 December 2026).
    pinned(
        &ServerMessage::Access {
            id: 5,
            levels: Levels::default(),
            tools: Vec::new(),
            simple_commands_unasked: vec![2, 7],
            auto_mode: Vec::new(),
        },
        r#"{"type":"access","id":5,"levels":{"read":true,"navigate":true,"write":false,"run":false},"tools":[],"simple_commands_unasked":[2,7]}"#,
    );
    // The panes in auto mode, only where there are some (30 December 2026):
    // without one the answer is byte for byte the old one, as above.
    pinned(
        &ServerMessage::Access {
            id: 6,
            levels: Levels::default(),
            tools: Vec::new(),
            simple_commands_unasked: Vec::new(),
            auto_mode: vec![3],
        },
        r#"{"type":"access","id":6,"levels":{"read":true,"navigate":true,"write":false,"run":false},"tools":[],"auto_mode":[3]}"#,
    );
    refused::<Tool>(r#"{"type":"current_access","pane":1}"#);
    refused::<Tool>(r#"{"type":"current_access","rules":true}"#);
}

#[test]
fn the_rights_in_the_panes_are_numbers_and_a_switch_and_take_no_argument() {
    pinned(
        &ServerMessage::PaneRights {
            id: 6,
            panes: vec![PaneRights {
                pane: 2,
                highest: None,
                simple_commands_unasked: true,
                auto_mode: false,
                permissions: 3,
                approval_sets: Vec::new(),
            }],
            isolated: 1,
            approval_sets: Vec::new(),
        },
        r#"{"type":"pane_rights","id":6,"panes":[{"pane":2,"simple_commands_unasked":true,"permissions":3}],"isolated":1}"#,
    );
    // The highest level of a pane, where it has a lower one of its own.
    pinned(
        &ServerMessage::PaneRights {
            id: 7,
            panes: vec![PaneRights {
                pane: 4,
                highest: Some(Level::Read),
                simple_commands_unasked: false,
                auto_mode: true,
                permissions: 0,
                approval_sets: Vec::new(),
            }],
            isolated: 0,
            approval_sets: Vec::new(),
        },
        r#"{"type":"pane_rights","id":7,"panes":[{"pane":4,"highest":1,"simple_commands_unasked":false,"auto_mode":true,"permissions":0}],"isolated":0}"#,
    );
    // Sets of approvals by their names and how many rules they have.
    pinned(
        &ServerMessage::PaneRights {
            id: 8,
            panes: vec![PaneRights {
                pane: 4,
                highest: None,
                simple_commands_unasked: false,
                auto_mode: false,
                permissions: 0,
                approval_sets: vec!["MR review".to_owned()],
            }],
            isolated: 0,
            approval_sets: vec![SetInfo {
                name: "MR review".to_owned(),
                rules: 2,
            }],
        },
        r#"{"type":"pane_rights","id":8,"panes":[{"pane":4,"simple_commands_unasked":false,"permissions":0,"approval_sets":["MR review"]}],"isolated":0,"approval_sets":[{"name":"MR review","rules":2}]}"#,
    );
    // It names no pane, asks for no rule and switches nothing.
    refused::<Tool>(r#"{"type":"list_pane_rights","pane":1}"#);
    refused::<Tool>(r#"{"type":"list_pane_rights","rules":true}"#);
    refused::<Tool>(r#"{"type":"list_pane_rights","approval_sets":["MR review"]}"#);
    refused::<Tool>(r#"{"type":"list_pane_rights","simple_commands_unasked":true}"#);
}

#[test]
fn every_tool_has_its_plain_form_and_says_whether_it_may_ask() {
    for name in Tool::NAMES {
        let plain = Tool::plain(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(plain.name(), name);
    }
    assert_eq!(Tool::plain("no_such_tool"), None);
    // The plain forms are the lower levels of the two tools that have two.
    assert_eq!(Tool::plain("write_text").unwrap().level(), Level::Write);
    assert_eq!(Tool::plain("send_key").unwrap().level(), Level::Write);
    // Level 4 may ask, and so may a link to a host not known, and since
    // 23 December 2026 (owner's decision D5) text and keys of level 3
    // where the pane does not wait for text as Mimir can prove it.
    for (name, asks) in [
        ("send_enter", true),
        ("run_command", true),
        ("name_pane", true),
        ("connect_profile", true),
        ("open_link", true),
        // Since 24 December 2026 (finding M1): a reference asks like a
        // link unless the user allowed its host.
        ("open_reference", true),
        ("write_text", true),
        ("send_key", true),
        ("focus_pane", false),
        ("current_access", false),
        ("list_pane_rights", false),
        ("end_auto_mode", false),
        // Never put to the user: the question it answers stands already.
        ("held_call", false),
        ("list_forwards", false),
        ("add_forward", true),
        // Since 24 December 2026 (finding L3): a forward the client did
        // not open itself is the user's to end.
        ("remove_forward", true),
    ] {
        assert_eq!(Tool::plain(name).unwrap().may_ask(), asks, "{name}");
    }
}

#[test]
fn a_pane_says_when_simple_commands_run_unasked_in_it() {
    // Set by the core from the switch the user set in the window
    // (21 December 2026); missing where it is off, so that the old form
    // stays as it was.
    pinned(
        &PaneInfo {
            pane: 2,
            title: "bash".into(),
            host: "pi".into(),
            active: true,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: true,
        },
        concat!(
            r#"{"pane":2,"title":"bash","host":"pi","#,
            r#""active":true,"minimized":false,"zoomed":false,"#,
            r#""simple_commands_unasked":true}"#
        ),
    );
    // A false is never written; one that is written is read.
    let off: PaneInfo = serde_json::from_str(
        r#"{"pane":2,"title":"bash","host":"pi","active":true,"minimized":false,"zoomed":false,"simple_commands_unasked":false}"#,
    )
    .unwrap();
    assert!(!off.simple_commands_unasked);
    refused::<PaneInfo>(
        r#"{"pane":2,"title":"bash","host":"pi","active":true,"minimized":false,"zoomed":false,"simple_commands_unasked":"yes"}"#,
    );
}

// The tools for port forwards.

#[test]
fn a_forward_names_its_profile_its_ports_and_at_most_a_host() {
    // With a host on the side of the host.
    pinned(
        &Tool::AddForward {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            local_port: 8080,
            remote_host: Some("127.0.0.1".to_owned()),
            remote_port: 80,
        },
        r#"{"type":"add_forward","profile":"0123456789abcdef0123456789abcdef","local_port":8080,"remote_host":"127.0.0.1","remote_port":80}"#,
    );
    // No address to listen on here: there is no field for one, whatever it
    // is called.
    for wire in [
        r#"{"type":"add_forward","profile":"p","local_port":3000,"remote_port":3000,"bind":"0.0.0.0"}"#,
        r#"{"type":"add_forward","profile":"p","local_port":3000,"remote_port":3000,"local_host":"0.0.0.0"}"#,
        r#"{"type":"add_forward","profile":"p","local_port":3000,"remote_port":3000,"remote":true}"#,
        r#"{"type":"remove_forward","profile":"p","local_port":3000,"all":true}"#,
        r#"{"type":"list_forwards","profile":"p"}"#,
    ] {
        refused::<Tool>(wire);
    }
    // A port is a port: no more than 65535, never negative, never text.
    for wire in [
        r#"{"type":"add_forward","profile":"p","local_port":65536,"remote_port":3000}"#,
        r#"{"type":"add_forward","profile":"p","local_port":-1,"remote_port":3000}"#,
        r#"{"type":"add_forward","profile":"p","local_port":"3000","remote_port":3000}"#,
        r#"{"type":"add_forward","profile":"p","local_port":3000}"#,
        r#"{"type":"add_forward","local_port":3000,"remote_port":3000}"#,
        r#"{"type":"remove_forward","profile":"p"}"#,
    ] {
        refused::<Tool>(wire);
    }
}

#[test]
fn the_list_of_forwards_has_profile_ports_and_host_and_nothing_else() {
    let answer = ServerMessage::Forwards {
        id: 4,
        forwards: vec![mimir_proto::PortForward {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            local_port: 3000,
            remote_host: "localhost".to_owned(),
            remote_port: 3000,
        }],
    };
    pinned(
        &answer,
        r#"{"type":"forwards","id":4,"forwards":[{"profile":"0123456789abcdef0123456789abcdef","local_port":3000,"remote_host":"localhost","remote_port":3000}]}"#,
    );
    refused::<ServerMessage>(
        r#"{"type":"forwards","id":4,"forwards":[{"profile":"p","local_port":3000,"remote_host":"localhost","remote_port":3000,"bind":"0.0.0.0"}]}"#,
    );
    // The tools name no pane. Opening one may ask, and so may ending one
    // since 24 December 2026 (finding L3: one the client did not open).
    assert_eq!(Tool::plain("list_forwards").unwrap().pane(), None);
    assert_eq!(Tool::plain("add_forward").unwrap().pane(), None);
    assert_eq!(Tool::plain("remove_forward").unwrap().pane(), None);
    assert!(Tool::plain("add_forward").unwrap().may_ask());
    assert!(Tool::plain("remove_forward").unwrap().may_ask());
    assert!(!Tool::plain("list_forwards").unwrap().may_ask());
}

// Arranging the window, and the sessions of this machine (21 December
// 2026, the gaps of the parity test).

#[test]
fn the_tools_that_arrange_the_window_take_their_words_and_nothing_more() {
    for page in Page::ALL {
        pinned(
            &Tool::ShowPage { page },
            &format!(r#"{{"type":"show_page","page":"{}"}}"#, page.word()),
        );
    }
    assert_eq!(
        Page::ALL.map(Page::word),
        ["settings", "ssh", "log", "sessions"]
    );
    assert_eq!(
        WindowPart::ALL.map(WindowPart::word),
        ["sidebar", "agent_panel"]
    );
    assert_eq!(
        PaneSide::ALL.map(PaneSide::word),
        ["left", "right", "above", "below"]
    );
    for side in PaneSide::ALL {
        pinned(&side, &format!(r#""{}""#, side.word()));
    }
    pinned(
        &Tool::FoldGroup {
            folder: Some(FOLDER.to_owned()),
            host: None,
            pane: None,
            folded: false,
        },
        r#"{"type":"fold_group","folder":"5f0c2a9e7b3d41c8a6e2f90b1d47c3aa","folded":false}"#,
    );
    pinned(
        &Tool::FoldGroup {
            folder: None,
            host: Some("pi5".to_owned()),
            pane: None,
            folded: true,
        },
        r#"{"type":"fold_group","host":"pi5","folded":true}"#,
    );
    // No page of the vault, the hooks, the rights of the clients or the
    // record, and nothing beside the page.
    for wrong in [
        r#"{"type":"show_page","page":"vault"}"#,
        r#"{"type":"show_page","page":"ai"}"#,
        r#"{"type":"show_page","page":"hooks"}"#,
        r#"{"type":"show_page","page":"record"}"#,
        r#"{"type":"show_page","page":"log","focus":true}"#,
        r#"{"type":"show_page"}"#,
        r#"{"type":"show_sidebar","width":300}"#,
        r#"{"type":"hide_sidebar","pane":1}"#,
        r#"{"type":"fold_group","pane":1}"#,
        r#"{"type":"fold_group","pane":1,"folded":"yes"}"#,
        r#"{"type":"fold_group","path":"/home/u","folded":true}"#,
        r#"{"type":"resize_split","pane":1,"side":"left","percent":10}"#,
        r#"{"type":"resize_split","pane":1,"side":"right"}"#,
        r#"{"type":"resize_split","pane":1,"side":"right","percent":1.5}"#,
        r#"{"type":"set_width","part":"vault","width":300}"#,
        r#"{"type":"set_width","part":"sidebar","width":-1}"#,
        r#"{"type":"move_pane","pane":1,"side":"left"}"#,
        r#"{"type":"move_pane","pane":1,"beside":2,"side":"middle"}"#,
        r#"{"type":"move_pane","pane":1,"beside":2,"side":"left","close":true}"#,
    ] {
        refused::<Tool>(wrong);
    }
    // Which numbers are fit is the gate's to say, in its own words.
    let read: Tool =
        serde_json::from_str(r#"{"type":"resize_split","pane":1,"side":"right","percent":0}"#)
            .unwrap();
    assert_eq!(
        read,
        Tool::ResizeSplit {
            pane: 1,
            side: Side::Right,
            percent: 0
        }
    );
    assert_eq!(MAX_RESIZE_PERCENT, 90);
    assert_eq!(MAX_PART_WIDTH, 4000);
}

#[test]
fn moving_a_pane_names_two_panes_and_both_are_held_to_the_rule_of_panes() {
    let moving = Tool::MovePane {
        pane: 3,
        beside: 5,
        side: PaneSide::Right,
    };
    assert_eq!(moving.pane(), Some(3));
    assert_eq!(moving.second_pane(), Some(5));
    // Every other tool names one pane at most.
    for (tool, _) in every_tool() {
        if !matches!(tool, Tool::MovePane { .. }) {
            assert_eq!(tool.second_pane(), None, "{tool:?}");
        }
    }
    // Folding the directory of a pane names that pane; a folder or a host
    // names none.
    let by_pane = Tool::FoldGroup {
        folder: None,
        host: None,
        pane: Some(4),
        folded: true,
    };
    assert_eq!(by_pane.pane(), Some(4));
    let by_host = Tool::FoldGroup {
        folder: None,
        host: Some("pi5".to_owned()),
        pane: None,
        folded: true,
    };
    assert_eq!(by_host.pane(), None);
    // None of them asks the user.
    for name in [
        "show_sidebar",
        "hide_sidebar",
        "show_page",
        "fold_group",
        "resize_split",
        "set_width",
        "move_pane",
    ] {
        let plain = Tool::plain(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(plain.level(), Level::Navigate, "{name}");
        assert!(!plain.may_ask(), "{name}");
    }
}

#[test]
fn what_arranging_changed_is_said_in_fixed_words_and_belongs_to_its_call() {
    pinned(&Change::SidebarShown {}, r#"{"what":"sidebar_shown"}"#);
    pinned(&Change::SidebarHidden {}, r#"{"what":"sidebar_hidden"}"#);
    pinned(
        &Change::PageShown { page: Page::Ssh },
        r#"{"what":"page_shown","page":"ssh"}"#,
    );
    pinned(
        &Change::GroupFolded { folded: true },
        r#"{"what":"group_folded","folded":true}"#,
    );
    pinned(
        &Change::SplitResized { pane: 2 },
        r#"{"what":"split_resized","pane":2}"#,
    );
    pinned(
        &Change::WidthSet {
            part: WindowPart::Sidebar,
            width: 320,
        },
        r#"{"what":"width_set","part":"sidebar","width":320}"#,
    );
    pinned(
        &Change::PaneMoved { pane: 2 },
        r#"{"what":"pane_moved","pane":2}"#,
    );

    assert!(Change::SidebarShown {}.belongs_to(&Tool::ShowSidebar {}));
    assert!(!Change::SidebarShown {}.belongs_to(&Tool::HideSidebar {}));
    assert!(Change::SidebarHidden {}.belongs_to(&Tool::HideSidebar {}));
    let log = Tool::ShowPage { page: Page::Log };
    assert!(Change::PageShown { page: Page::Log }.belongs_to(&log));
    assert!(!Change::PageShown {
        page: Page::Settings
    }
    .belongs_to(&log));
    let fold = Tool::FoldGroup {
        folder: None,
        host: Some("pi5".to_owned()),
        pane: None,
        folded: true,
    };
    assert!(Change::GroupFolded { folded: true }.belongs_to(&fold));
    assert!(!Change::GroupFolded { folded: false }.belongs_to(&fold));
    let resize = Tool::ResizeSplit {
        pane: 2,
        side: Side::Right,
        percent: 10,
    };
    assert!(Change::SplitResized { pane: 2 }.belongs_to(&resize));
    assert!(!Change::SplitResized { pane: 3 }.belongs_to(&resize));
    let width = Tool::SetWidth {
        part: WindowPart::AgentPanel,
        width: 9,
    };
    // The width the window held it to, of the part that was named.
    assert!(Change::WidthSet {
        part: WindowPart::AgentPanel,
        width: 320
    }
    .belongs_to(&width));
    assert!(!Change::WidthSet {
        part: WindowPart::Sidebar,
        width: 9
    }
    .belongs_to(&width));
    let moving = Tool::MovePane {
        pane: 2,
        beside: 1,
        side: PaneSide::Below,
    };
    assert!(Change::PaneMoved { pane: 2 }.belongs_to(&moving));
    assert!(!Change::PaneMoved { pane: 1 }.belongs_to(&moving));
    // What may be so already: the sidebar, a page, a group. A border that
    // did not move or a pane that did not go is a refusal, not nothing.
    for tool in [Tool::ShowSidebar {}, Tool::HideSidebar {}, log, fold] {
        assert!(Change::Nothing {}.belongs_to(&tool), "{tool:?}");
    }
    for tool in [resize, moving] {
        assert!(!Change::Nothing {}.belongs_to(&tool), "{tool:?}");
    }
    assert!(Change::WidthSet {
        part: WindowPart::Sidebar,
        width: 320
    }
    .sentence()
    .contains("320 pixels"));
}

#[test]
fn the_sessions_of_this_machine_are_named_by_a_word_no_profile_can_have() {
    // An id of a profile is 32 characters of 0-9 and a-f: never this.
    assert_eq!(THIS_MACHINE, "local");
    for tool in [
        Tool::ListHostSessions {
            profile: THIS_MACHINE.to_owned(),
        },
        Tool::OpenHostSession {
            profile: THIS_MACHINE.to_owned(),
            session: "pane-2".to_owned(),
            name: None,
        },
        Tool::EndHostSession {
            profile: THIS_MACHINE.to_owned(),
            session: "pane-2".to_owned(),
        },
    ] {
        // The same levels as on a host, and no pane named.
        let on_a_host = match &tool {
            Tool::ListHostSessions { .. } => Level::Read,
            _ => Level::Run,
        };
        assert_eq!(tool.level(), on_a_host, "{tool:?}");
        assert_eq!(tool.pane(), None, "{tool:?}");
    }
    pinned(
        &Tool::EndHostSession {
            profile: THIS_MACHINE.to_owned(),
            session: "pane-2".to_owned(),
        },
        r#"{"type":"end_host_session","profile":"local","session":"pane-2"}"#,
    );
}

/// No call of a client moves the keyboard (finding H1 of 24 December 2026),
/// so none is told that it did: an agent that believes it would tell the
/// user to type into a pane that does not have it. Found on 26 December 2026
/// in the built program.
#[test]
fn a_client_that_points_at_a_pane_is_not_told_that_it_has_the_keyboard() {
    let said = Change::Focused { pane: 3 }.sentence();
    assert!(said.contains("Pane 3 is marked for the user"), "{said}");
    assert!(said.contains("keyboard stays"), "{said}");
}
