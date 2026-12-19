//! The requests of the test interface that the window answers. They exist
//! so that a test of the whole program can find things on the screen and
//! see what the program itself holds as clipboard content.

use gpui::{px, size, App, Window};
use mimir_proto::{ControlResponse, ErrorCode, Response, UiRequest, UiResponse};

use crate::workspace::Workspace;

/// The largest width or height a test may give the window, in pixels.
const MAX_WINDOW_EXTENT: u32 = 16_384;

/// Answers a request for the window.
pub fn answer(
    request: &UiRequest,
    workspace: &Workspace,
    window: &mut Window,
    cx: &mut App,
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
