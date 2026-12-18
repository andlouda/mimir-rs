//! GPUI prototype for milestone 0, probe 2: the terminal element of
//! `mimir-ui` in a real window, with real fonts, the real renderer, real
//! timers and the real clipboard.
//!
//! The grid is fed from a file. `--script` then performs one of the
//! acceptance tests from docs/SPEC.md with mouse events that enter GPUI where
//! the platform backends hand theirs in (`Window::dispatch_event`). What this
//! does not cover is the delivery of pointer events by the display server.
//!
//! `probe/terminal-probe.sh` drives this program under a private X11 and a
//! private Wayland server and reads the clipboard with an independent client;
//! the observations are in `docs/PROBE-RESULTS.md`.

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
use mimir_term::Terminal;
use mimir_ui::terminal::{self, Geometry, TerminalView};

const USAGE: &str = "\
usage: terminal --feed <PATH> [options]

  --feed <PATH>        terminal output (raw bytes) to feed into the grid
  --columns <N>        grid width (default 80)
  --rows <N>           grid height (default 24)
  --scrollback <N>     rows of history (default 100000)
  --script <NAME>      wrapped: drag from the cell after the prompt to the end
                         of the fourth row (acceptance test 1)
                       history: press at the cursor, hold the pointer above the
                         pane until the oldest row is shown, release
                         (acceptance test 2)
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

#[derive(Clone, Copy, PartialEq)]
enum Script {
    Wrapped,
    History,
}

struct Options {
    feed: Vec<u8>,
    columns: usize,
    rows: usize,
    scrollback: usize,
    script: Option<Script>,
    wait_key: bool,
    ready_file: Option<PathBuf>,
    stop_file: Option<PathBuf>,
    hold: Duration,
}

fn parse_args() -> Result<Options, String> {
    let mut feed = None;
    let mut options = Options {
        feed: Vec::new(),
        columns: 80,
        rows: 24,
        scrollback: 100_000,
        script: None,
        wait_key: false,
        ready_file: None,
        stop_file: None,
        hold: Duration::from_millis(120_000),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg}: missing {what}"));
        let number = |text: String| {
            text.parse::<usize>()
                .map_err(|_| format!("not a number: {text}"))
        };
        match arg.as_str() {
            "--feed" => feed = Some(PathBuf::from(value("path")?)),
            "--columns" => options.columns = number(value("number")?)?,
            "--rows" => options.rows = number(value("number")?)?,
            "--scrollback" => options.scrollback = number(value("number")?)?,
            "--script" => {
                options.script = Some(match value("name")?.as_str() {
                    "wrapped" => Script::Wrapped,
                    "history" => Script::History,
                    other => return Err(format!("unknown script: {other}")),
                })
            }
            "--wait-key" => options.wait_key = true,
            "--ready-file" => options.ready_file = Some(PathBuf::from(value("path")?)),
            "--stop-file" => options.stop_file = Some(PathBuf::from(value("path")?)),
            "--hold-ms" => options.hold = Duration::from_millis(number(value("number")?)? as u64),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let feed = feed.ok_or("missing --feed")?;
    options.feed =
        std::fs::read(&feed).map_err(|err| format!("cannot read {}: {err}", feed.display()))?;
    if options.columns == 0 || options.rows == 0 {
        return Err("the grid needs at least one column and one row".into());
    }
    Ok(options)
}

fn note(message: impl AsRef<str>) {
    eprintln!("terminal-probe: {}", message.as_ref());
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

/// Waits until the element has been painted and returns where.
async fn geometry_of(cx: &mut AsyncApp, view: &Entity<TerminalView>) -> Option<Geometry> {
    let start = Instant::now();
    loop {
        if let Some(geometry) = cx.update(|cx| view.read(cx).geometry()) {
            return Some(geometry);
        }
        if start.elapsed() > Duration::from_secs(20) {
            return None;
        }
        sleep(cx, POLL).await;
    }
}

/// Runs the script and returns the status line, or `None` if it got stuck.
async fn run_script(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    view: &Entity<TerminalView>,
    script: Script,
) -> Option<String> {
    let geometry = geometry_of(cx, view).await?;
    let start = Instant::now();
    match script {
        Script::Wrapped => {
            let columns = cx.update(|cx| view.read(cx).terminal().columns());
            press(cx, window, geometry.cell_center(0, 2));
            drag_to(cx, window, geometry.cell_center(3, columns - 1));
            sleep(cx, Duration::from_millis(100)).await;
            release(cx, window, geometry.cell_center(3, columns - 1));
        }
        Script::History => {
            let cursor = cx.update(|cx| view.read(cx).terminal().cursor());
            press(
                cx,
                window,
                geometry.cell_center(cursor.line.max(0) as usize, cursor.column),
            );
            // Far above the pane: the further away, the faster the view scrolls.
            let above = point(px(40.), geometry.bounds.top() - px(2000.));
            drag_to(cx, window, above);
            loop {
                let (offset, history) = cx.update(|cx| {
                    let terminal = view.read(cx).terminal();
                    (terminal.display_offset(), terminal.history_size())
                });
                if offset == history {
                    break;
                }
                if start.elapsed() > Duration::from_secs(100) {
                    note(format!("stuck at row {offset} of {history}"));
                    return None;
                }
                sleep(cx, POLL).await;
            }
            release(cx, window, above);
        }
    }
    sleep(cx, Duration::from_millis(200)).await;
    let status = cx.update(|cx| {
        let view = view.read(cx);
        let terminal = view.terminal();
        format!(
            "selected_bytes={} display_offset={} history={} cell={}x{} script_ms={}",
            view.selected_text().map_or(0, |text| text.len()),
            terminal.display_offset(),
            terminal.history_size(),
            f32::from(geometry.cell_width),
            f32::from(geometry.line_height),
            start.elapsed().as_millis()
        )
    });
    Some(status)
}

async fn run_probe(cx: &mut AsyncApp, options: Options) -> u8 {
    note(format!("backend={}", cx.update(|cx| cx.compositor_name())));
    let key_presses = Rc::new(Cell::new(0u32));
    cx.update(|cx| {
        terminal::init(cx);
        let key_presses = key_presses.clone();
        cx.observe_keystrokes(move |_event, _window, _cx| {
            key_presses.set(key_presses.get() + 1);
        })
        .detach();
    });

    let mut grid = Terminal::new(options.columns, options.rows, options.scrollback);
    grid.feed(&options.feed);

    // Room for the grid at the default font plus a margin.
    let window_size = size(
        px(9. * options.columns as f32 + 20.),
        px(18. * options.rows as f32 + 20.),
    );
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
            let view = cx.new(|cx| TerminalView::new(grid, cx));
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
    if let Some(script) = options.script {
        if options.wait_key {
            while key_presses.get() == 0 && start.elapsed() < options.hold {
                sleep(cx, POLL).await;
            }
        }
        note("script starts");
        match run_script(cx, window, &view, script).await {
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
            eprintln!("terminal: {message}\n\n{USAGE}");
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
