//! The Mimir program: one window with a workspace, and the core behind it.

use std::process::ExitCode;
use std::rc::Rc;

use gpui::{
    px, size, App, AppContext, AsyncApp, Bounds, Focusable, TitlebarOptions, WindowBounds,
    WindowOptions,
};
use gpui_platform::application;
use mimir_core::{Core, CoreOptions};
use mimir_proto::Event;
use mimir_ui::client::CoreClient;
use mimir_ui::workspace::{self, Workspace, WorkspaceEvent};
use tokio::sync::mpsc::Receiver;

/// Events of the core handled between two frames at most.
const EVENT_BATCH: usize = 64;

fn main() -> ExitCode {
    rust_i18n::set_locale(mimir_ui::locale_from(|name| std::env::var(name).ok()));

    // The core has threads of its own; the interface keeps the main thread.
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("mimir-core")
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("mimir: cannot start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (core, events) = {
        let _inside = runtime.enter();
        Core::start(CoreOptions::from_environment())
    };

    let client = core.clone();
    application().run(move |cx: &mut App| {
        workspace::init(cx);
        cx.spawn(async move |cx: &mut AsyncApp| run(cx, client, events).await)
            .detach();
    });

    // The window is gone. End the programs in the panes before leaving.
    runtime.block_on(core.stop());
    ExitCode::SUCCESS
}

/// Opens the window and hands the core's events to its workspace until
/// either is gone.
async fn run(cx: &mut AsyncApp, core: Core, mut events: Receiver<Event>) {
    let options = cx.update(|cx| WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1000.), px(650.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Mimir".into()),
            ..Default::default()
        }),
        ..Default::default()
    });
    let opened = cx
        .open_window(options, move |window, cx| {
            let client: Rc<dyn CoreClient> = Rc::new(core);
            let workspace = cx.new(|cx| Workspace::new(client, cx));
            window.focus(&workspace.focus_handle(cx), cx);
            workspace
        })
        .await;
    let window = match opened {
        Ok(window) => window,
        Err(error) => {
            eprintln!("mimir: cannot open a window: {error:#}");
            cx.update(|cx| cx.quit());
            return;
        }
    };

    cx.update(|cx| {
        if let Ok(workspace) = window.entity(cx) {
            cx.subscribe(&workspace, |_, event: &WorkspaceEvent, cx| {
                let WorkspaceEvent::Empty = event;
                cx.quit();
            })
            .detach();
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });

    let mut batch = Vec::with_capacity(EVENT_BATCH);
    while events.recv_many(&mut batch, EVENT_BATCH).await > 0 {
        let delivered = cx.update(|cx| {
            window.update(cx, |workspace, window, cx| {
                for event in batch.drain(..) {
                    workspace.handle_event(event, window, cx);
                }
            })
        });
        if delivered.is_err() {
            break;
        }
    }
}
