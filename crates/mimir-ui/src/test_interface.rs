//! The requests of the test interface that the window answers. They exist
//! so that a test of the whole program can find things on the screen, see
//! what the program itself holds as clipboard content and what it shows of
//! the agents, and reach the few places the keys of a private display
//! server do not reach (see `crate::workspace`, module `shown`).

use gpui::{px, size, Context, Window};
use mimir_proto::{
    ControlResponse, ErrorCode, PaneId, Response, SidebarLine, SidebarPane, UiRequest, UiResponse,
};

use crate::agent_panel::PanelState;
use crate::sidebar::{waiting_count, Line};
use crate::workspace::Workspace;

/// The largest width or height a test may give the window, in pixels.
const MAX_WINDOW_EXTENT: u32 = 16_384;

/// Whether a request for the core that came in through the test interface
/// is asked of the core as a client's, not as the user's: the three
/// requests about the earlier sessions of an agent (finding R5-M2 of the
/// review of the earlier sessions).
///
/// Isolation holds in test mode too. The list of earlier sessions names
/// directories, what was typed last and the line that resumes a session,
/// also of sessions that ran in isolated panes; `TypeResume` starts such a
/// session in a pane whoever holds the socket can read; the records say
/// which panes ran isolated. Nothing here can tell which of them the
/// socket may have, so it gets none: asked as a client's, the core refuses
/// all three with its one sentence, before any host is asked.
pub fn asked_as_a_client(request: &mimir_proto::Request) -> bool {
    matches!(
        request,
        mimir_proto::Request::AgentSessions { .. }
            | mimir_proto::Request::TypeResume { .. }
            | mimir_proto::Request::IsolatedPaneRecords {}
    )
}

/// Answers a request for the window.
pub fn answer(
    request: &UiRequest,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ControlResponse {
    let error = |code, message: &str| {
        ControlResponse::Core(Response::Error {
            code,
            message: message.to_owned(),
        })
    };
    match request {
        // Answered by the program before a request gets here: the gate of
        // AI access is not the window's.
        UiRequest::SetAiAccess { .. } => ControlResponse::Core(Response::Error {
            code: ErrorCode::Invalid,
            message: "this request is not for the window".to_owned(),
        }),
        UiRequest::WindowInfo {} => {
            // The position is the one the window system reports; the size
            // is the area the workspace paints on.
            let position = window.bounds().origin;
            let area = window.viewport_size();
            ControlResponse::Ui(UiResponse::Window {
                x: position.x.into(),
                y: position.y.into(),
                width: area.width.into(),
                height: area.height.into(),
                scale: window.scale_factor(),
            })
        }
        UiRequest::ResizeWindow { width, height } => {
            let allowed = 1..=MAX_WINDOW_EXTENT;
            if !allowed.contains(width) || !allowed.contains(height) {
                return error(
                    ErrorCode::Invalid,
                    "a window is 1 to 16384 pixels wide and high",
                );
            }
            window.resize(size(px(*width as f32), px(*height as f32)));
            ControlResponse::Core(Response::Done)
        }
        UiRequest::PaneGeometry { pane } => {
            let Some(view) = workspace.pane_view(*pane) else {
                return error(ErrorCode::UnknownPane, "there is no such pane");
            };
            let view = view.read(cx);
            let Some(geometry) = view.geometry() else {
                return error(ErrorCode::Busy, "the pane has not been painted yet");
            };
            let terminal = view.terminal();
            ControlResponse::Ui(UiResponse::PaneGeometry {
                x: geometry.bounds.origin.x.into(),
                y: geometry.bounds.origin.y.into(),
                cell_width: geometry.cell_width.into(),
                line_height: geometry.line_height.into(),
                columns: terminal.columns() as u16,
                rows: terminal.screen_lines() as u16,
                display_offset: terminal.display_offset() as u32,
                history: terminal.history_size() as u32,
            })
        }
        UiRequest::AgentsShown {} => {
            // How much the panel shows, never what: the words of an agent
            // are not for this interface.
            let panel = workspace.agent_panel_shown();
            let shown_panel = workspace.agent_panel().read(cx);
            let content = shown_panel.content();
            let state = shown_panel.shown_state().map(|state| match state {
                PanelState::Working => "working",
                PanelState::Waiting => "waiting",
                PanelState::Done => "done",
                PanelState::Unknown => "unknown",
            });
            let waiting = waiting_count(workspace.sidebar().read(cx).overview());
            ControlResponse::Ui(UiResponse::AgentsShown {
                panel,
                agent: content.map(|content| content.agent.clone()),
                state: state.map(str::to_owned),
                turns: content.map_or(0, |content| {
                    u32::try_from(content.turns.len()).unwrap_or(u32::MAX)
                }),
                waiting: u32::try_from(waiting).unwrap_or(u32::MAX),
            })
        }
        UiRequest::PanesShown {} => ControlResponse::Ui(workspace.panes_shown(window, cx)),
        UiRequest::ShowPage { page } => {
            workspace.show_page_for_test(*page, window, cx);
            ControlResponse::Core(Response::Done)
        }
        UiRequest::OpenProfilePane { profile } => {
            if workspace.open_profile_pane_for_test(profile.clone(), window, cx) {
                ControlResponse::Core(Response::Done)
            } else {
                error(ErrorCode::Invalid, "the window knows no such profile")
            }
        }
        UiRequest::AnswerHooksOffer { set_up } => {
            if workspace.answer_hooks_offer_for_test(*set_up, window, cx) {
                ControlResponse::Core(Response::Done)
            } else {
                error(ErrorCode::Invalid, "no offer stands in a pane")
            }
        }
        UiRequest::SidebarRows {} => {
            // A pane the user isolated is not there for this interface, as
            // for every other way in.
            let isolated = workspace.isolated_panes();
            let sidebar = workspace.sidebar().read(cx);
            let lines = sidebar
                .painted_rows()
                .into_iter()
                .filter_map(|row| {
                    let pane = row_pane(&row.line);
                    if pane.is_some_and(|pane| isolated.contains(&pane)) {
                        return None;
                    }
                    Some(SidebarLine {
                        kind: line_kind(&row.line).to_owned(),
                        pane,
                        folder: row.folder,
                        x: row.bounds.origin.x.into(),
                        y: row.bounds.origin.y.into(),
                        width: row.bounds.size.width.into(),
                        height: row.bounds.size.height.into(),
                    })
                })
                .collect();
            let overview = sidebar.overview();
            let in_folders = overview.folders.iter().flat_map(|folder| {
                folder
                    .rows
                    .iter()
                    .map(move |row| (row.pane, Some(folder.id.clone())))
            });
            let outside = overview
                .hosts
                .iter()
                .flat_map(|host| &host.directories)
                .flat_map(|directory| &directory.rows)
                .map(|row| (row.pane, None));
            let panes = in_folders
                .chain(outside)
                .filter(|(pane, _)| !isolated.contains(pane))
                .map(|(pane, folder)| SidebarPane { pane, folder })
                .collect();
            ControlResponse::Ui(UiResponse::SidebarRows { lines, panes })
        }
        UiRequest::ShowRecord { pane, profile } => {
            workspace.show_record_for_test(*pane, profile.clone(), window, cx);
            ControlResponse::Core(Response::Done)
        }
        UiRequest::RecordShown {} => ControlResponse::Ui(workspace.record_shown(cx)),
        UiRequest::PressOnRecordPage { control } => {
            if workspace.press_on_record_for_test(control, window, cx) {
                ControlResponse::Core(Response::Done)
            } else {
                error(ErrorCode::Invalid, "no such action on the page Verlauf")
            }
        }
        UiRequest::EditProfile { profile } => {
            if workspace.edit_profile_for_test(profile.as_deref(), window, cx) {
                ControlResponse::Core(Response::Done)
            } else {
                error(ErrorCode::Invalid, "the window knows no such profile")
            }
        }
        UiRequest::OpenKeyPicker { pane } => {
            if workspace.open_key_picker_for_test(*pane, cx) {
                ControlResponse::Core(Response::Done)
            } else {
                error(ErrorCode::UnknownPane, "there is no such pane")
            }
        }
        UiRequest::ReadClipboard { primary } => {
            let item = if *primary {
                cx.read_from_primary()
            } else {
                cx.read_from_clipboard()
            };
            ControlResponse::Ui(UiResponse::Clipboard {
                text: item.and_then(|item| item.text()),
            })
        }
    }
}

/// What a line of the sidebar is, in a fixed word.
fn line_kind(line: &Line) -> &'static str {
    match line {
        Line::Folder { .. } => "folder",
        Line::Agent(_) | Line::Pane(_) | Line::InFolder(_) => "pane",
        Line::Host { .. } => "host",
        Line::Directory { .. } => "directory",
        Line::Session { .. } => "session",
        Line::End { .. } => "end",
        Line::Profile { .. } => "profile",
        Line::Choice { .. } => "choice",
        Line::NewFolder => "new_folder",
    }
}

/// The pane of the line of a pane.
fn row_pane(line: &Line) -> Option<PaneId> {
    match line {
        Line::Agent(row) | Line::Pane(row) | Line::InFolder(row) => Some(row.pane),
        _ => None,
    }
}
