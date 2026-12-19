//! GPUI prototype for milestone 0, probe 3: the answer view of `mimir-ui`
//! in a real window, with real fonts, the real renderer and the real
//! clipboard.
//!
//! The view shows a Markdown file. `--script code` selects the first code
//! block with mouse events that enter GPUI where the platform backends hand
//! theirs in (`Window::dispatch_event`); this is acceptance test 3 from
//! docs/SPEC.md. `probe/markdown-probe.sh` drives this program under a
//! private X11 and a private Wayland server and reads the clipboard with an
//! independent client; the observations are in `docs/PROBE-RESULTS.md`.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    point, prelude::*, px, size, AnyWindowHandle, App, AsyncApp, Bounds, Entity, Focusable,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput,
    Point, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use mimir_ui::markdown::{self, BlockKind, DocPoint, MarkdownView};

const USAGE: &str = "\
usage: markdown --file <PATH> [options]

  --file <PATH>        Markdown text to show
  --width <N>          window width in pixels (default 760)
  --height <N>         window height in pixels (default 640)
  --script code        drag from the first character of the first code block
                       to its lower right corner (acceptance test 3)
  --wait-key           start the script after the first key press in the window
                       (GPUI's Wayland backend needs the serial of a key or
                       button press before it may set the clipboard)
  --ready-file <PATH>  write one status line to PATH once the script is done
  --stop-file <PATH>   exit as soon as PATH exists
  --hold-ms <N>        exit after N ms at the latest (default 120000)

exit status: 0 done, 2 usage or file error, 3 the script did not finish";

const EXIT_OK: u8 = 0;
const EXIT_USAGE: u8 = 2;
const EXIT_SCRIPT: u8 = 3;
const POLL: Duration = Duration::from_millis(25);

struct Options {
    source: String,
    width: f32,
    height: f32,
    script: bool,
    wait_key: bool,
    ready_file: Option<PathBuf>,
    stop_file: Option<PathBuf>,
    hold: Duration,
}

fn parse_args() -> Result<Options, String> {
    let mut file = None;
    let mut options = Options {
        source: String::new(),
        width: 760.,
        height: 640.,
        script: false,
        wait_key: false,
        ready_file: None,
        stop_file: None,
        hold: Duration::from_millis(120_000),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg}: missing {what}"));
        let number = |text: String| {
            text.parse::<u32>()
                .map_err(|_| format!("not a number: {text}"))
        };
        match arg.as_str() {
            "--file" => file = Some(PathBuf::from(value("path")?)),
            "--width" => options.width = number(value("number")?)? as f32,
            "--height" => options.height = number(value("number")?)? as f32,
            "--script" => match value("name")?.as_str() {
                "code" => options.script = true,
                other => return Err(format!("unknown script: {other}")),
            },
            "--wait-key" => options.wait_key = true,
            "--ready-file" => options.ready_file = Some(PathBuf::from(value("path")?)),
            "--stop-file" => options.stop_file = Some(PathBuf::from(value("path")?)),
            "--hold-ms" => options.hold = Duration::from_millis(number(value("number")?)? as u64),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let file = file.ok_or("missing --file")?;
    options.source = std::fs::read_to_string(&file)
        .map_err(|err| format!("cannot read {}: {err}", file.display()))?;
    Ok(options)
}

fn note(message: impl AsRef<str>) {
    eprintln!("markdown-probe: {}", message.as_ref());
}

/// Writes `line` so that a watching script never sees a partial file.
fn write_status(path: &Path, line: &str) {
    let temporary = path.with_extension("tmp");
    let result = std::fs::write(&temporary, format!("{line}\n"))
        .and_then(|()| std::fs::rename(&temporary, path));
    if let Err(err) = result {
        note(format!("cannot write {}: {err}", path.display()));
    }
}

async fn sleep(cx: &AsyncApp, duration: Duration) {
    cx.background_executor().timer(duration).await;
}

/// Hands a mouse event to the window the way a platform backend does.
fn send(cx: &mut AsyncApp, window: AnyWindowHandle, event: PlatformInput) {
    let result = window.update(cx, |_, window, cx| {
        window.dispatch_event(event, cx);
    });
    if let Err(err) = result {
        note(format!("the window is gone: {err:#}"));
    }
}

fn press(cx: &mut AsyncApp, window: AnyWindowHandle, position: Point<Pixels>) {
    let event = MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    };
    send(cx, window, PlatformInput::MouseDown(event));
}

fn drag_to(cx: &mut AsyncApp, window: AnyWindowHandle, position: Point<Pixels>) {
    let event = MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::none(),
    };
    send(cx, window, PlatformInput::MouseMove(event));
}

fn release(cx: &mut AsyncApp, window: AnyWindowHandle, position: Point<Pixels>) {
    let event = MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
    };
    send(cx, window, PlatformInput::MouseUp(event));
}

/// Selects the first code block and returns the status line, or `None` if
/// the view has no code block or was never laid out.
async fn run_script(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    view: &Entity<MarkdownView>,
) -> Option<String> {
    let block = cx.update(|cx| {
        let blocks = view.read(cx).document().blocks();
        blocks
            .iter()
            .position(|block| matches!(block.kind, BlockKind::Code { .. }))
    })?;
    let start = Instant::now();
    let (from, bounds) = loop {
        let laid_out = cx.update(|cx| {
            let view = view.read(cx);
            view.position_of(DocPoint::new(block, 0))
                .zip(view.block_bounds(block))
        });
        if let Some(laid_out) = laid_out {
            break laid_out;
        }
        if start.elapsed() > Duration::from_secs(20) {
            return None;
        }
        sleep(cx, POLL).await;
    };
    let corner = point(bounds.right() - px(1.), bounds.bottom() - px(1.));
    press(cx, window, from);
    drag_to(cx, window, corner);
    sleep(cx, Duration::from_millis(100)).await;
    release(cx, window, corner);
    sleep(cx, Duration::from_millis(200)).await;
    let status = cx.update(|cx| {
        let view = view.read(cx);
        format!(
            "block={block} selected_bytes={} block_width={} block_height={}",
            view.selected_text().map_or(0, |text| text.len()),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        )
    });
    Some(status)
}

async fn run_probe(cx: &mut AsyncApp, options: Options) -> u8 {
    note(format!("backend={}", cx.update(|cx| cx.compositor_name())));
    let key_presses = Rc::new(Cell::new(0u32));
    cx.update(|cx| {
        markdown::init(cx);
        let key_presses = key_presses.clone();
        cx.observe_keystrokes(move |_event, _window, _cx| {
            key_presses.set(key_presses.get() + 1);
        })
        .detach();
    });

    let window_size = size(px(options.width), px(options.height));
    let source = options.source.clone();
    let window_options = cx.update(|cx| WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            window_size,
            cx,
        ))),
        ..Default::default()
    });
    let opened = cx
        .open_window(window_options, move |window, cx| {
            let view = cx.new(|cx| MarkdownView::new(&source, cx));
            let focus = view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            view
        })
        .await;
    let handle = match opened {
        Ok(handle) => handle,
        Err(err) => {
            note(format!("cannot open a window: {err:#}"));
            return EXIT_SCRIPT;
        }
    };
    let Ok(view) = handle.entity(cx) else {
        return EXIT_SCRIPT;
    };
    let window: AnyWindowHandle = handle.into();
    let start = Instant::now();

    let mut code = EXIT_OK;
    if options.script {
        if options.wait_key {
            while key_presses.get() == 0 && start.elapsed() < options.hold {
                sleep(cx, POLL).await;
            }
        }
        note("script starts");
        match run_script(cx, window, &view).await {
            Some(status) => {
                note(&status);
                if let Some(path) = &options.ready_file {
                    write_status(path, &status);
                }
            }
            None => code = EXIT_SCRIPT,
        }
    }

    while start.elapsed() < options.hold {
        if options.stop_file.as_deref().is_some_and(Path::exists) {
            break;
        }
        sleep(cx, POLL).await;
    }
    code
}

fn main() -> ExitCode {
    env_logger::init();
    let options = match parse_args() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("markdown: {message}\n\n{USAGE}");
            return ExitCode::from(EXIT_USAGE);
        }
    };

    let exit_code = Rc::new(Cell::new(EXIT_OK));
    let result = exit_code.clone();
    application().run(move |cx: &mut App| {
        cx.spawn(async move |cx: &mut AsyncApp| {
            let code = run_probe(cx, options).await;
            result.set(code);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    ExitCode::from(exit_code.get())
}
