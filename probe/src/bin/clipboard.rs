//! GPUI probe for milestone 0, probe 4: the clipboard under Wayland and X11.
//!
//! One action per process, chosen on the command line, so that every check
//! can cross a process boundary: one process writes a selection and keeps
//! serving it, a different process reads it. Reading back inside the writing
//! process proves nothing, because both GPUI backends answer such a read from
//! an in-process copy.
//!
//! `probe/clipboard-probe.sh` drives this program headlessly; the observations
//! are in `docs/PROBE-RESULTS.md`.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    div, prelude::*, px, rgb, size, AnyWindowHandle, App, AsyncApp, Bounds, ClipboardEntry,
    ClipboardItem, Context, FocusHandle, Image, ImageFormat, KeyDownEvent, Window, WindowBounds,
    WindowOptions,
};
use gpui_platform::application;

const USAGE: &str = "\
usage: clipboard <action> [options]

actions:
  write-text <TEXT>           write TEXT to the clipboard
  write-text-file <PATH>      write the UTF-8 contents of PATH to the clipboard
  write-primary <TEXT>        write TEXT to the primary selection
  write-primary-file <PATH>   write the UTF-8 contents of PATH to the primary selection
  write-image <PNG_PATH>      write PNG_PATH to the clipboard as an image entry
  read-text                   read the clipboard and print its text
  read-primary                read the primary selection and print its text
  read-image <OUT_PATH>       read the clipboard and save the image bytes to OUT_PATH

options:
  --out <PATH>         read-text, read-primary: write the exact bytes to PATH, not stdout
  --no-window          do not open a window
  --wait-key           write actions: wait for a key press in the window before writing
                       (GPUI's Wayland backend needs the serial of a key or button press)
  --key-ms <N>         how long --wait-key waits (default 10000)
  --activate-ms <N>    how long to wait for the window to become active (default 3000)
  --read-ms <N>        how long read actions poll for the wanted content (default 3000)
  --hold-ms <N>        write actions: serve the selection for at most N ms (default 30000)
  --ready-file <PATH>  write one status line to PATH once a write action has settled
  --stop-file <PATH>   write actions: exit as soon as PATH exists

exit status: 0 done, 2 usage or file error, 3 wanted content not available,
             4 the write did not make this process the selection owner";

const EXIT_OK: u8 = 0;
const EXIT_USAGE: u8 = 2;
const EXIT_NOT_AVAILABLE: u8 = 3;
const EXIT_NOT_OWNER: u8 = 4;

const POLL: Duration = Duration::from_millis(25);
/// How long a write waits for the compositor to confirm the new selection.
const CONFIRM: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    Clipboard,
    Primary,
}

impl Selection {
    fn name(self) -> &'static str {
        match self {
            Selection::Clipboard => "clipboard",
            Selection::Primary => "primary",
        }
    }

    fn read(self, cx: &App) -> Option<ClipboardItem> {
        match self {
            Selection::Clipboard => cx.read_from_clipboard(),
            Selection::Primary => cx.read_from_primary(),
        }
    }

    fn write(self, cx: &App, item: ClipboardItem) {
        match self {
            Selection::Clipboard => cx.write_to_clipboard(item),
            Selection::Primary => cx.write_to_primary(item),
        }
    }
}

enum Action {
    Write {
        selection: Selection,
        item: ClipboardItem,
    },
    ReadText {
        selection: Selection,
    },
    ReadImage {
        out: PathBuf,
    },
}

struct Options {
    action: Action,
    label: String,
    out: Option<PathBuf>,
    window: bool,
    wait_key: bool,
    key_wait: Duration,
    activate_wait: Duration,
    read_wait: Duration,
    hold: Duration,
    ready_file: Option<PathBuf>,
    stop_file: Option<PathBuf>,
}

fn parse_args() -> Result<Options, String> {
    let mut args = std::env::args().skip(1);
    let action_name = args.next().ok_or("missing action")?;
    let mut operand = |what: &str| args.next().ok_or(format!("{action_name}: missing {what}"));

    let read_text_file = |path: String| {
        let bytes = std::fs::read(&path).map_err(|err| format!("{path}: {err}"))?;
        String::from_utf8(bytes).map_err(|err| format!("{path}: {err}"))
    };

    let action = match action_name.as_str() {
        "write-text" => Action::Write {
            selection: Selection::Clipboard,
            item: ClipboardItem::new_string(operand("TEXT")?),
        },
        "write-text-file" => Action::Write {
            selection: Selection::Clipboard,
            item: ClipboardItem::new_string(read_text_file(operand("PATH")?)?),
        },
        "write-primary" => Action::Write {
            selection: Selection::Primary,
            item: ClipboardItem::new_string(operand("TEXT")?),
        },
        "write-primary-file" => Action::Write {
            selection: Selection::Primary,
            item: ClipboardItem::new_string(read_text_file(operand("PATH")?)?),
        },
        "write-image" => {
            let path = operand("PNG_PATH")?;
            let bytes = std::fs::read(&path).map_err(|err| format!("{path}: {err}"))?;
            Action::Write {
                selection: Selection::Clipboard,
                item: ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, bytes)),
            }
        }
        "read-text" => Action::ReadText {
            selection: Selection::Clipboard,
        },
        "read-primary" => Action::ReadText {
            selection: Selection::Primary,
        },
        "read-image" => Action::ReadImage {
            out: PathBuf::from(operand("OUT_PATH")?),
        },
        other => return Err(format!("unknown action {other:?}")),
    };

    let mut options = Options {
        action,
        label: action_name,
        out: None,
        window: true,
        wait_key: false,
        key_wait: Duration::from_millis(10_000),
        activate_wait: Duration::from_millis(3_000),
        read_wait: Duration::from_millis(3_000),
        hold: Duration::from_millis(30_000),
        ready_file: None,
        stop_file: None,
    };

    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag}: missing value"));
        let millis = |text: String| {
            text.parse::<u64>()
                .map(Duration::from_millis)
                .map_err(|err| format!("{text:?}: {err}"))
        };
        match flag.as_str() {
            "--out" => options.out = Some(PathBuf::from(value()?)),
            "--no-window" => options.window = false,
            "--wait-key" => options.wait_key = true,
            "--key-ms" => options.key_wait = millis(value()?)?,
            "--activate-ms" => options.activate_wait = millis(value()?)?,
            "--read-ms" => options.read_wait = millis(value()?)?,
            "--hold-ms" => options.hold = millis(value()?)?,
            "--ready-file" => options.ready_file = Some(PathBuf::from(value()?)),
            "--stop-file" => options.stop_file = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown option {other:?}")),
        }
    }
    Ok(options)
}

/// One line per clipboard entry kind, without the content itself.
fn describe(item: &ClipboardItem) -> String {
    let parts: Vec<String> = item
        .entries()
        .iter()
        .map(|entry| match entry {
            ClipboardEntry::String(string) => format!("text({} bytes)", string.text().len()),
            ClipboardEntry::Image(image) => format!(
                "image({}, {} bytes)",
                image.format().mime_type(),
                image.bytes().len()
            ),
            ClipboardEntry::ExternalPaths(paths) => format!("paths({})", paths.paths().len()),
        })
        .collect();
    if parts.is_empty() {
        "no entries".to_string()
    } else {
        parts.join(" + ")
    }
}

fn first_image(item: &ClipboardItem) -> Option<&Image> {
    item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image),
        _ => None,
    })
}

fn has_text_entry(item: &ClipboardItem) -> bool {
    item.entries()
        .iter()
        .any(|entry| matches!(entry, ClipboardEntry::String(_)))
}

fn note(message: impl AsRef<str>) {
    eprintln!("clipboard-probe: {}", message.as_ref());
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

struct ProbeView {
    focus: FocusHandle,
    key_presses: Rc<Cell<u32>>,
    label: String,
}

impl Render for ProbeView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let key_presses = self.key_presses.clone();
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(move |_event: &KeyDownEvent, _window, _cx| {
                key_presses.set(key_presses.get() + 1);
            })
            .bg(rgb(0x0c0e14))
            .text_color(rgb(0xd0d4dc))
            .p_4()
            .child(format!("Mimir clipboard probe: {}", self.label))
    }
}

async fn open_probe_window(
    cx: &AsyncApp,
    label: String,
    key_presses: Rc<Cell<u32>>,
) -> Option<AnyWindowHandle> {
    let options = cx.update(|cx| WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(420.0), px(120.0)),
            cx,
        ))),
        ..Default::default()
    });
    let opened = cx
        .open_window(options, move |window, cx| {
            let view = cx.new(|cx| ProbeView {
                focus: cx.focus_handle(),
                key_presses,
                label,
            });
            let focus = view.read(cx).focus.clone();
            window.focus(&focus, cx);
            view
        })
        .await;
    match opened {
        Ok(handle) => Some(handle.into()),
        Err(err) => {
            note(format!("cannot open a window: {err:#}"));
            None
        }
    }
}

/// Waits until the window reports itself active. Returns whether it did.
async fn wait_until_active(cx: &mut AsyncApp, window: AnyWindowHandle, limit: Duration) -> bool {
    let start = Instant::now();
    loop {
        let active = window
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false);
        if active || start.elapsed() >= limit {
            return active;
        }
        sleep(cx, POLL).await;
    }
}

async fn run_write(
    cx: &mut AsyncApp,
    options: &Options,
    selection: Selection,
    item: &ClipboardItem,
    key_presses: &Cell<u32>,
    active: bool,
) -> u8 {
    let mut key_seen = key_presses.get() > 0;
    if options.wait_key {
        let start = Instant::now();
        while !key_seen && start.elapsed() < options.key_wait {
            sleep(cx, POLL).await;
            key_seen = key_presses.get() > 0;
        }
        if !key_seen {
            note("no key press arrived; writing anyway");
        }
    }

    cx.update(|cx| selection.write(cx, item.clone()));

    // A read in the writing process is answered from GPUI's own copy, and only
    // while this process owns the selection. It therefore tells whether the
    // write took effect, not whether another program can fetch the content.
    let start = Instant::now();
    let mut owner = false;
    while !owner && start.elapsed() < CONFIRM {
        owner = cx.update(|cx| selection.read(cx).as_ref() == Some(item));
        if !owner {
            sleep(cx, POLL).await;
        }
    }

    let status = format!(
        "wrote selection={} content=[{}] owner={} key={} active={}",
        selection.name(),
        describe(item),
        if owner { "yes" } else { "no" },
        if key_seen { "yes" } else { "no" },
        if active { "yes" } else { "no" },
    );
    note(&status);
    if let Some(path) = &options.ready_file {
        write_status(path, &status);
    }
    if !owner {
        return EXIT_NOT_OWNER;
    }

    let start = Instant::now();
    while start.elapsed() < options.hold {
        if options.stop_file.as_deref().is_some_and(Path::exists) {
            break;
        }
        sleep(cx, POLL).await;
    }
    EXIT_OK
}

/// Polls `selection` until `wanted` accepts its content or the time is up.
/// Returns the last content seen and the longest single read call.
async fn poll_selection(
    cx: &mut AsyncApp,
    selection: Selection,
    limit: Duration,
    wanted: impl Fn(&ClipboardItem) -> bool,
) -> (Option<ClipboardItem>, Duration) {
    let start = Instant::now();
    let mut slowest = Duration::ZERO;
    loop {
        let call = Instant::now();
        let item = cx.update(|cx| selection.read(cx));
        slowest = slowest.max(call.elapsed());
        let done = item.as_ref().is_some_and(&wanted);
        if done || start.elapsed() >= limit {
            return (item, slowest);
        }
        sleep(cx, POLL).await;
    }
}

async fn run_read_text(cx: &mut AsyncApp, options: &Options, selection: Selection) -> u8 {
    let (item, slowest) = poll_selection(cx, selection, options.read_wait, has_text_entry).await;
    let seen = item.as_ref().map_or("nothing".to_string(), describe);
    note(format!(
        "read selection={} content=[{seen}] slowest_read_ms={}",
        selection.name(),
        slowest.as_millis()
    ));
    let Some(text) = item.filter(has_text_entry).and_then(|item| item.text()) else {
        // `ClipboardItem::text` is `None` for an empty string, which is a
        // valid clipboard content: report it as empty text, not as missing.
        return match cx.update(|cx| selection.read(cx)) {
            Some(item) if has_text_entry(&item) => emit_text(options, ""),
            _ => EXIT_NOT_AVAILABLE,
        };
    };
    emit_text(options, &text)
}

fn emit_text(options: &Options, text: &str) -> u8 {
    match &options.out {
        Some(path) => {
            if let Err(err) = std::fs::write(path, text.as_bytes()) {
                note(format!("cannot write {}: {err}", path.display()));
                return EXIT_USAGE;
            }
        }
        None => {
            use std::io::Write as _;
            let mut stdout = std::io::stdout().lock();
            if stdout
                .write_all(text.as_bytes())
                .and_then(|()| stdout.flush())
                .is_err()
            {
                return EXIT_USAGE;
            }
        }
    }
    EXIT_OK
}

async fn run_read_image(cx: &mut AsyncApp, options: &Options, out: &Path) -> u8 {
    let (item, slowest) = poll_selection(cx, Selection::Clipboard, options.read_wait, |item| {
        first_image(item).is_some()
    })
    .await;
    let seen = item.as_ref().map_or("nothing".to_string(), describe);
    note(format!(
        "read selection=clipboard content=[{seen}] slowest_read_ms={}",
        slowest.as_millis()
    ));
    let Some(image) = item.as_ref().and_then(first_image) else {
        return EXIT_NOT_AVAILABLE;
    };
    if let Err(err) = std::fs::write(out, image.bytes()) {
        note(format!("cannot write {}: {err}", out.display()));
        return EXIT_USAGE;
    }
    EXIT_OK
}

async fn run_probe(cx: &mut AsyncApp, options: Options) -> u8 {
    let key_presses = Rc::new(Cell::new(0u32));
    note(format!(
        "action={} backend={}",
        options.label,
        cx.update(|cx| cx.compositor_name())
    ));

    let mut active = false;
    if options.window {
        let window = open_probe_window(cx, options.label.clone(), key_presses.clone()).await;
        if let Some(window) = window {
            active = wait_until_active(cx, window, options.activate_wait).await;
        }
        note(format!(
            "window={} active={}",
            if window.is_some() { "open" } else { "failed" },
            if active { "yes" } else { "no" }
        ));
    }

    match &options.action {
        Action::Write { selection, item } => {
            run_write(cx, &options, *selection, item, &key_presses, active).await
        }
        Action::ReadText { selection } => run_read_text(cx, &options, *selection).await,
        Action::ReadImage { out } => run_read_image(cx, &options, out).await,
    }
}

fn main() -> ExitCode {
    env_logger::init();
    let options = match parse_args() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("clipboard: {message}\n\n{USAGE}");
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
