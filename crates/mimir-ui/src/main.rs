//! The Mimir program: one window with a workspace, and the core behind it.

use std::path::Path;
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
use mimir_ui::startup::{
    choose_render_path, parse_arguments, settings_path, Command, Graphics, RenderPath, Settings,
};
use mimir_ui::workspace::{self, Workspace, WorkspaceEvent};
use rust_i18n::t;
use tokio::sync::mpsc::Receiver;

// The texts are the ones of the library; this makes `t!` find them here.
rust_i18n::i18n!("locales", fallback = "en");

/// Events of the core handled between two frames at most.
const EVENT_BATCH: usize = 64;

/// The variable that tells the Vulkan loader which drivers to use.
const VULKAN_DRIVERS: &str = "VK_ICD_FILENAMES";
/// Exit code for wrong arguments.
const EXIT_USAGE: u8 = 2;

fn main() -> ExitCode {
    let variable = |name: &str| std::env::var(name).ok();
    rust_i18n::set_locale(mimir_ui::locale_from(variable));

    let options = match parse_arguments(std::env::args().skip(1)) {
        Ok(Command::Run(options)) => options,
        Ok(Command::Help) => {
            println!("{}", t!("cli.help"));
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("mimir {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(argument) => {
            eprintln!("mimir: {}", t!("cli.wrong_argument", argument = argument));
            eprintln!("{}", t!("cli.help"));
            return ExitCode::from(EXIT_USAGE);
        }
    };

    // What the user has to be told once the window is there.
    let mut notices: Vec<String> = Vec::new();
    let settings = match settings_path(variable).map(|path| Settings::load(&path)) {
        Some(Ok(settings)) => settings,
        Some(Err(error)) => {
            notices.push(t!("notice.settings_invalid", reason = error.to_string()).into_owned());
            Settings::default()
        }
        None => Settings::default(),
    };
    let rendering = options.rendering.unwrap_or(settings.rendering);
    let mut core_options = CoreOptions::from_environment();
    match choose_render_path(rendering, &Graphics::detect(Path::new("/"))) {
        Ok(RenderPath::Gpu) => {}
        Ok(RenderPath::FaultyGpu) => notices.push(t!("notice.faulty_gpu").into_owned()),
        Ok(RenderPath::Software { driver }) => {
            // The choice is for this window only: programs in the panes keep
            // what the user had set. No other thread runs yet.
            core_options
                .environment
                .push((VULKAN_DRIVERS.to_owned(), variable(VULKAN_DRIVERS)));
            std::env::set_var(VULKAN_DRIVERS, driver);
        }
        Err(_) => {
            eprintln!("mimir: {}", t!("cli.no_software_driver"));
            return ExitCode::FAILURE;
        }
    }

    // The core has threads of its own; the interface keeps the main thread.
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("mimir-core")
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!(
                "mimir: {}",
                t!("cli.cannot_start", reason = error.to_string())
            );
            return ExitCode::FAILURE;
        }
    };
    let (core, events) = {
        let _inside = runtime.enter();
        Core::start(core_options)
    };

    let client = core.clone();
    application().run(move |cx: &mut App| {
        workspace::init(cx);
        cx.spawn(async move |cx: &mut AsyncApp| run(cx, client, events, notices).await)
            .detach();
    });

    // The window is gone. End the programs in the panes before leaving.
    runtime.block_on(core.stop());
    ExitCode::SUCCESS
}

/// Opens the window and hands the core's events to its workspace until
/// either is gone.
async fn run(cx: &mut AsyncApp, core: Core, mut events: Receiver<Event>, notices: Vec<String>) {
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
            if !notices.is_empty() {
                workspace.update(cx, |workspace, cx| {
                    workspace.show_notice(notices.join(" · "), cx)
                });
            }
            window.focus(&workspace.focus_handle(cx), cx);
            workspace
        })
        .await;
    let window = match opened {
        Ok(window) => window,
        Err(error) => {
            eprintln!(
                "mimir: {}",
                t!("cli.no_window", reason = format!("{error:#}"))
            );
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
