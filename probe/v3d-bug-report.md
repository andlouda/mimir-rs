<!--
Draft of a bug report for the GPUI project (https://github.com/zed-industries/zed).
Not filed yet. It is in English because the project is. The German summary and
the measurements are in docs/PROBE-RESULTS.md, probe 1.
-->

# Linux, Raspberry Pi 5 (V3D, Vulkan): stale rows stay on screen while scrolling a `uniform_list`

## Summary

On a Raspberry Pi 5, a GPUI window that renders through the Pi's GPU (V3D 7.1, Mesa driver V3DV) shows stale content while scrolling: rows from earlier frames stay on screen and overlap the new ones. The window is drawn correctly again as soon as the pointer leaves it. With Mesa's software Vulkan driver (lavapipe) on the same machine the same program renders correctly and smoothly.

## Environment

| | |
| --- | --- |
| Machine | Raspberry Pi 5, 4 cores, 16 GB |
| OS | Debian 12 (bookworm), aarch64, kernel 6.12.34+rpt-rpi-2712 |
| Session | Wayland, compositor labwc 0.8.4 |
| GPU and driver | V3D 7.1.10.2, Mesa 24.2.8 (`mesa-vulkan-drivers` 24.2.8-1~bpo12+rpt4), Vulkan loader 1.3.239 |
| GPUI | `gpui` 0.3.0 and `gpui_platform` 0.3.0 from crates.io, features `font-kit`, `wayland`, `x11`; `wgpu` 31.0.1 |
| Rust | 1.100.1 |

Renderer log at start:

```text
Found 2 GPU adapter(s):
  - V3D 7.1.10.2 (vendor=0x14e4, device=0x55701c33, backend=Vulkan, type=IntegratedGpu)
  - llvmpipe (LLVM 15.0.6, 128 bits) (vendor=0x10005, device=0x0000, backend=Vulkan, type=Cpu)
Testing adapter: V3D 7.1.10.2 (Vulkan)...
WARN Dual-source blending not available on this GPU. Subpixel text antialiasing will be disabled.
Selected GPU (passed configuration test): V3D 7.1.10.2 (Vulkan)
```

## Steps to reproduce

1. Build the program below (`cargo run --release`). It opens one window with 20,000 rows of monospace text in a `uniform_list`.
2. Put the pointer inside the window and scroll with the mouse wheel.

## Observed

Rows that were on screen before the scroll stay visible and overlap the rows of the new position. Moving the pointer out of the window makes the window redraw correctly. Resizing the window is fine.

## Expected

Every frame shows only the rows of the current scroll position, as it does with lavapipe.

## What was tried

| Start | Result |
| --- | --- |
| `cargo run --release` (V3D selected) | the artifacts described above |
| `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.aarch64.json cargo run --release` (lavapipe) | correct and smooth |
| `VK_ICD_FILENAMES=/dev/null cargo run --release` (no Vulkan driver) | does not start: `Failed to create surface for any enabled backend` |
| `MESA_VK_DEVICE_SELECT=10005:0 cargo run --release` | no effect, GPUI still selects V3D |

Not tested: `GPUI_DEVICE_ID`, a newer Mesa, and whether the artifacts also appear under X11 (the window opens there; the result was not recorded).

## Minimal program

`Cargo.toml`:

```toml
[package]
name = "mimir-probe"
version = "0.1.0"
edition = "2021"

[dependencies]
gpui = "=0.3.0"
gpui_platform = { version = "=0.3.0", features = ["font-kit", "wayland", "x11"] }
env_logger = "0.11"
```

`src/main.rs`:

```rust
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
            .child(div().p_2().child("scroll with the pointer inside the window"))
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
```

## Workaround

Software rendering with lavapipe:

```sh
VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.aarch64.json <program>
```
