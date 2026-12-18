//! GPUI probe for milestone 0: a window with 20,000 monospace lines in a
//! virtualised list. Built and run on the Raspberry Pi 5 on 2026-12-18.
//! See docs/PROBE-RESULTS.md for how to run it and what was observed.

use gpui::{
    div, prelude::*, px, rgb, size, uniform_list, App, Bounds, Context, Window, WindowBounds,
    WindowOptions,
};
use gpui_platform::application;

const LINES: usize = 20_000;

struct Probe;

fn line_text(i: usize) -> String {
    let kind = ["INFO ", "DEBUG", "WARN ", "TRACE"][i % 4];
    format!(
        "{i:>6} | {kind} | build //src/app:target_{:03} | äöü ✓ → │ ├── {}",
        i % 250,
        "x".repeat(20 + (i * 7) % 60)
    )
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0c0e14))
            .text_color(rgb(0xd0d4dc))
            .font_family("DejaVu Sans Mono")
            .text_sm()
            .child(
                div()
                    .p_2()
                    .text_color(rgb(0x63b3ed))
                    .child("Mimir-Probe: scrollen, Fenster ziehen, auf Ruckeln achten"),
            )
            .child(
                div().flex_1().overflow_hidden().child(
                    uniform_list("lines", LINES, |range, _window, _cx| {
                        let mut items = Vec::new();
                        for i in range {
                            items.push(
                                div()
                                    .id(i)
                                    .px_2()
                                    .bg(if i % 2 == 0 { rgb(0x0c0e14) } else { rgb(0x10131b) })
                                    .child(line_text(i)),
                            );
                        }
                        items
                    })
                    .h_full(),
                ),
            )
    }
}

fn main() {
    env_logger::init();
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.0), px(700.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Probe),
        )
        .detach_and_log_err(cx);
    });
}
