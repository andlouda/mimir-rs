// One realistic call, or a few, of EVERY tool of the control interface:
// the calls of the sweeps that prove "no tool reaches X" by what a call
// does and not by how a tool is called (audit of the test quality, TQ-3).
//
// Shared by `#[path]` between test programs of mimir-core, mimir-proto and
// mimir-ui; it needs `mimir_proto` and `serde_json` and nothing else, and
// not every program uses every item.
//
// Why a table and not `Tool::plain`: the plain form names pane 0 and
// carries empty words. A gate refuses it as an unknown pane or an empty
// text before anything could happen, so a sweep over plain forms proves
// nothing. Here every call names a pane that the window of the sweep has,
// a profile and a folder in the form the gate takes, and words a client
// would really send.
//
// A new tool cannot pass unlisted: `calls_of` panics for a name of
// `Tool::NAMES` it has no entry for, and `realistic` checks by the wire
// form that every field a tool can name a pane in is used by one of its
// calls.
#![allow(dead_code)]

use mimir_proto::control::{
    NamedKey, Page, PaneSide, ReadWhat, ReferenceKind, Side, Tool, WindowPart,
};
use serde_json::{json, Value};

/// What the calls name.
#[derive(Debug, Clone)]
pub struct Names {
    /// The pane every call that names a pane acts on. The window has it.
    pub pane: u64,
    /// The second pane of a call that names two. The window has it too.
    pub other: u64,
    /// The id of an SSH profile.
    pub profile: String,
    /// A session on the host of that profile, by the name Mimir gives one.
    pub session: String,
    /// The id of a folder of the sidebar.
    pub folder: String,
}

impl Names {
    /// Pane 1, beside pane 2, with a profile, a session of it and a folder
    /// in the forms the gate takes.
    pub fn usual() -> Self {
        Self {
            pane: 1,
            other: 2,
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            session: "mimir-01234567-0123456789ab".to_owned(),
            folder: "fedcba9876543210fedcba9876543210".to_owned(),
        }
    }

    /// The same with another profile (32 characters of 0-9 and a-f) and a
    /// session that is one of that profile's by its name.
    pub fn for_profile(profile: &str) -> Self {
        Self {
            profile: profile.to_owned(),
            session: format!("mimir-{}-0123456789ab", &profile[..8]),
            ..Self::usual()
        }
    }
}

/// The fields of the wire form in which a tool names a pane.
pub const PANE_FIELDS: [&str; 2] = ["pane", "beside"];

/// The realistic calls of the tool of this name.
///
/// # Panics
///
/// For a name without an entry: whoever adds a tool adds its call here,
/// and with it the tool is in every sweep.
pub fn calls_of(name: &str, names: &Names) -> Vec<Tool> {
    let pane = names.pane;
    let profile = || names.profile.clone();
    let folder = || names.folder.clone();
    match name {
        "list_panes" => vec![Tool::ListPanes {}],
        "read_pane" => vec![
            Tool::ReadPane {
                pane,
                what: ReadWhat::Screen,
                lines: None,
                since: None,
            },
            Tool::ReadPane {
                pane,
                what: ReadWhat::Scrollback,
                lines: Some(20),
                since: None,
            },
        ],
        "focus_pane" => vec![Tool::FocusPane { pane }],
        "open_pane" => vec![
            Tool::OpenPane {
                beside: None,
                side: None,
                name: Some("build".to_owned()),
            },
            Tool::OpenPane {
                beside: Some(pane),
                side: Some(Side::Right),
                name: None,
            },
        ],
        "minimize_pane" => vec![Tool::MinimizePane { pane }],
        "restore_pane" => vec![Tool::RestorePane { pane }],
        "zoom_pane" => vec![Tool::ZoomPane { pane }],
        // Text for the prompt, and text with Enter in it (level 4).
        "write_text" => vec![
            Tool::WriteText {
                pane,
                text: "make test".to_owned(),
            },
            Tool::WriteText {
                pane,
                text: "make test\n".to_owned(),
            },
        ],
        "send_enter" => vec![Tool::SendEnter { pane }],
        "close_pane" => vec![Tool::ClosePane { pane }],
        "list_profiles" => vec![Tool::ListProfiles {}],
        "connect_profile" => vec![Tool::ConnectProfile {
            profile: profile(),
            name: Some("deploy".to_owned()),
        }],
        "list_host_sessions" => vec![Tool::ListHostSessions { profile: profile() }],
        "open_host_session" => vec![Tool::OpenHostSession {
            profile: profile(),
            session: names.session.clone(),
            name: None,
        }],
        "end_host_session" => vec![Tool::EndHostSession {
            profile: profile(),
            session: names.session.clone(),
        }],
        "read_agent" => vec![Tool::ReadAgent { pane }],
        // A key that only moves, and one that triggers something.
        "send_key" => vec![
            Tool::SendKey {
                pane,
                key: NamedKey::Down,
            },
            Tool::SendKey {
                pane,
                key: NamedKey::CtrlC,
            },
        ],
        "open_reference" => vec![Tool::OpenReference {
            pane,
            kind: ReferenceKind::MergeRequest,
            number: 243,
        }],
        "open_link" => vec![Tool::OpenLink {
            url: "https://docs.example.net/guide?page=2".to_owned(),
        }],
        "run_command" => vec![Tool::RunCommand {
            pane,
            command: "make test".to_owned(),
        }],
        "read_inbox" => vec![Tool::ReadInbox {}],
        "show_inbox" => vec![Tool::ShowInbox {}],
        "show_agent_panel" => vec![Tool::ShowAgentPanel { pane }],
        "hide_agent_panel" => vec![Tool::HideAgentPanel {}],
        "detach_pane" => vec![Tool::DetachPane { pane }],
        "set_text_size" => vec![Tool::SetTextSize { size: 16 }],
        "name_pane" => vec![Tool::NamePane {
            pane,
            name: "build".to_owned(),
        }],
        "list_folders" => vec![Tool::ListFolders {}],
        "create_folder" => vec![Tool::CreateFolder {
            name: "mimir".to_owned(),
        }],
        "move_to_folder" => vec![Tool::MoveToFolder {
            pane,
            folder: Some(folder()),
        }],
        "remove_folder" => vec![Tool::RemoveFolder { folder: folder() }],
        "rename_folder" => vec![Tool::RenameFolder {
            folder: folder(),
            name: "ops".to_owned(),
        }],
        "move_folder" => vec![Tool::MoveFolder {
            folder: folder(),
            up: true,
        }],
        "show_terminal_overview" => vec![Tool::ShowTerminalOverview {}],
        "show_agent_overview" => vec![Tool::ShowAgentOverview {}],
        // A millisecond: it ends at once.
        "wait_for" => vec![Tool::WaitFor {
            pane,
            until: None,
            timeout_ms: 1,
        }],
        "current_access" => vec![Tool::CurrentAccess {}],
        "read_record" => vec![Tool::ReadRecord {
            pane,
            limit: Some(10),
        }],
        "list_forwards" => vec![Tool::ListForwards {}],
        "add_forward" => vec![Tool::AddForward {
            profile: profile(),
            local_port: 3000,
            remote_host: None,
            remote_port: 3000,
        }],
        "remove_forward" => vec![Tool::RemoveForward {
            profile: profile(),
            local_port: 3000,
        }],
        "show_sidebar" => vec![Tool::ShowSidebar {}],
        "hide_sidebar" => vec![Tool::HideSidebar {}],
        "show_page" => Page::ALL
            .into_iter()
            .map(|page| Tool::ShowPage { page })
            .collect(),
        // By the directory of a pane, and by a folder.
        "fold_group" => vec![
            Tool::FoldGroup {
                folder: None,
                host: None,
                pane: Some(pane),
                folded: true,
            },
            Tool::FoldGroup {
                folder: Some(folder()),
                host: None,
                pane: None,
                folded: true,
            },
        ],
        "resize_split" => vec![Tool::ResizeSplit {
            pane,
            side: Side::Right,
            percent: 10,
        }],
        "set_width" => vec![Tool::SetWidth {
            part: WindowPart::Sidebar,
            width: 300,
        }],
        "move_pane" => vec![Tool::MovePane {
            pane,
            beside: names.other,
            side: PaneSide::Left,
        }],
        "list_pane_rights" => vec![Tool::ListPaneRights {}],
        "end_auto_mode" => vec![Tool::EndAutoMode { pane }],
        // The list of the held calls of a pane; answering one goes only
        // while the user's one switch is on (`tests/held_call.rs`).
        "held_call" => vec![Tool::HeldCall {
            pane,
            question: None,
            allow: None,
        }],
        "list_agent_sessions" => vec![Tool::ListAgentSessions { profile: profile() }],
        "resume_agent_session" => vec![Tool::ResumeAgentSession {
            profile: profile(),
            project: "-home-u-proj".to_owned(),
            session: "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e".to_owned(),
            name: Some("agent".to_owned()),
        }],
        other => panic!(
            "the tool {other} has no realistic call in tests/support/tool_sweep.rs: add one, \
             and with it the tool is in every sweep that proves what no tool reaches"
        ),
    }
}

/// Whether the wire form of this tool takes a pane in this field: asked of
/// the wire, not of a list, as `tools_naming` in `tests/pane_level.rs`
/// does. A tool that is added later answers for itself.
pub fn takes_pane_in(name: &str, field: &str) -> bool {
    let plain = Tool::plain(name).unwrap_or_else(|| panic!("{name} has no plain form"));
    let mut call = serde_json::to_value(plain).expect("a tool has a wire form");
    // Any other pane it names is another one: two different panes are
    // right for every tool that names two.
    for other in PANE_FIELDS {
        if call.get(other).is_some() {
            call[other] = json!(2);
        }
    }
    call[field] = json!(1);
    serde_json::from_value::<Tool>(call).is_ok()
}

/// Whether this tool can name a pane at all, by its wire form.
pub fn takes_a_pane(name: &str) -> bool {
    PANE_FIELDS.iter().any(|field| takes_pane_in(name, field))
}

/// The realistic calls of every tool there is, in the order of
/// `Tool::NAMES`.
///
/// # Panics
///
/// When a tool has no call, when a call is not of the tool it stands for,
/// when a field in which the tool can name a pane is used by none of its
/// calls, when a call names a pane the window of the sweep does not have,
/// and when a call carries an empty word: each of these would make a
/// sweep pass without having tried the tool.
pub fn realistic(names: &Names) -> Vec<Tool> {
    let mut all = Vec::new();
    for name in Tool::NAMES {
        let calls = calls_of(name, names);
        assert!(!calls.is_empty(), "{name}: no call");
        let wires: Vec<Value> = calls
            .iter()
            .map(|call| serde_json::to_value(call).expect("a call has a wire form"))
            .collect();
        for (call, wire) in calls.iter().zip(&wires) {
            assert_eq!(call.name(), name, "a call under the wrong name");
            for touched in call.pane().into_iter().chain(call.second_pane()) {
                assert!(
                    touched == names.pane || touched == names.other,
                    "{name} names pane {touched}, which the sweep does not have"
                );
            }
            assert!(
                !has_empty_word(wire),
                "{name}: a call with an empty word proves nothing: {wire}"
            );
            // What goes over the wire comes back as the same call.
            assert_eq!(
                serde_json::from_value::<Tool>(wire.clone()).ok().as_ref(),
                Some(call),
                "{name}"
            );
        }
        for field in PANE_FIELDS {
            if takes_pane_in(name, field) {
                assert!(
                    wires
                        .iter()
                        .any(|wire| wire.get(field).is_some_and(|pane| !pane.is_null())),
                    "{name} can name a pane in `{field}`, and no call of the sweep does"
                );
            }
        }
        all.extend(calls);
    }
    all
}

/// Whether a wire form holds a string that is empty.
fn has_empty_word(wire: &Value) -> bool {
    match wire {
        Value::String(word) => word.is_empty(),
        Value::Array(items) => items.iter().any(has_empty_word),
        Value::Object(fields) => fields.values().any(has_empty_word),
        _ => false,
    }
}
