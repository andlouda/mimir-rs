# GPUI 0.3.0 notes for mimir-ui

Written 2026-12-18 as a brief for the terminal element. Every name and signature below was read from the crate sources; nothing is from memory. Probes 2 and 3 (docs/PROBE-RESULTS.md) built on it: `src/terminal.rs` and `src/markdown/view.rs` use what sections 1 to 7 describe, and their tests in `tests/` are the running proof. Check these notes against the sources again when the GPUI pin moves.

## How to read this

Path prefixes (all under `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`):

| Prefix | Crate |
| --- | --- |
| `G/` | `gpui-0.3.0/` |
| `M/` | `gpui-macros-0.3.0/` |
| `P/` | `gpui_platform-0.3.0/` |
| `L/` | `gpui_platform_linux-0.3.0/` |
| `S/` | `gpui_scheduler-0.3.0/` |
| `W/` | `gpui_renderer_wgpu-0.3.0/` |

Confidence tags:

- **RUN**: compiled and executed on 2026-12-18 in a throwaway reference program with seven `#[gpui::test]` tests. That program is gone; the terminal element in `src/terminal.rs` is its successor.
- **SRC**: read in the source, not executed.
- **UNVERIFIED**: could not be checked here.

The snippets were cut from that reference program, so they are RUN unless tagged otherwise.

## 1. Custom element

### `Element` trait (`G/src/element.rs:53-144`)

```rust
pub trait Element: 'static + Sized {
    type RequestLayoutState: 'static;
    type PrepaintState: 'static;
    fn id(&self) -> Option<ElementId>;
    fn source_location(&self) -> Option<&'static panic::Location<'static>>;
    fn request_layout(&mut self, id: Option<&GlobalElementId>, inspector_id: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState);
    fn prepaint(&mut self, id: Option<&GlobalElementId>, inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, request_layout: &mut Self::RequestLayoutState,
        window: &mut Window, cx: &mut App) -> Self::PrepaintState;
    fn paint(&mut self, id: Option<&GlobalElementId>, inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState, window: &mut Window, cx: &mut App);
    // default-implemented: a11y_role, write_a11y_info, a11y_synthetic_children, into_any
}
```

- `id` and `source_location` are both required; return `None` from each.
- `IntoElement` (`G/src/element.rs:155-167`) has a blanket impl `impl<T: Element> IntoElement for T` (`:146-152`). Do not implement `IntoElement` for an element type yourself; it would conflict.
- Phase rules are enforced by debug assertions (`G/src/window.rs:283-296`):
  - `window.request_layout(style: Style, children: impl IntoIterator<Item = LayoutId>, cx) -> LayoutId` (`G/src/window.rs:6115`): request_layout or prepaint.
  - `window.insert_hitbox(bounds, HitboxBehavior) -> Hitbox` (`:6284`): prepaint only.
  - `window.set_focus_handle(&FocusHandle, &App)` (`:6321`): prepaint only.
  - `paint_quad`, `on_mouse_event`, `on_key_event`, `on_action`, `set_key_context`, `set_cursor_style`: paint only.
- Every element gets its own dispatch node automatically (`G/src/element.rs:480-489`), so `set_focus_handle`, `set_key_context` and `window.on_action` work inside a custom element without extra setup (SRC).
- The view entity is not borrowed during prepaint/paint. `self.view.read(cx)` and `self.view.update(cx, ..)` are both fine there (RUN). Updating without `cx.notify()` is the way to hand the painted geometry back to the view.

Minimal skeleton that fills its parent:

```rust
impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaint;   // { hitbox: Hitbox, geometry: Geometry }

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

    fn request_layout(&mut self, _id: Option<&GlobalElementId>, _inspector_id: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }
    // prepaint and paint: see sections 2 and 3
}
```

For content-sized layout there is `window.request_measured_layout(style, measure)` with `measure: Fn(Size<Option<Pixels>>, Size<AvailableSpace>, &mut Window, &mut App) -> Size<Pixels> + 'static` (`G/src/window.rs:6147-6150`, SRC).

### `canvas` (`G/src/elements/canvas.rs:10-13`)

```rust
pub fn canvas<T>(
    prepaint: impl 'static + FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> T,
    paint: impl 'static + FnOnce(Bounds<Pixels>, T, &mut Window, &mut App),
) -> Canvas<T>
```

`Canvas<T>` implements `Styled` (`:83-87`), so `.size_full()` works. The prepaint closure runs in the prepaint phase (hitbox allowed), the paint closure in the paint phase (quads, text, mouse listeners allowed). RUN: `canvas_variant` test.

It suffices for everything the probe needs (grid, selection quads, mouse handlers). A real `Element` is only needed for an element id / per-element state, custom measuring, accessibility, or calling `set_focus_handle` yourself. Recommendation: use the `Element` impl; it is 60 lines more and keeps the typed prepaint state.

```rust
gpui::canvas(
    move |bounds, window, _cx| window.insert_hitbox(bounds, HitboxBehavior::Normal),
    move |bounds, hitbox: Hitbox, window, _cx| {
        window.set_cursor_style(gpui::CursorStyle::IBeam, &hitbox);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, gpui::hsla(0., 0., 0.1, 1.)));
        });
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| { /* ... */ });
    },
)
.size_full()
```

## 2. Text and backgrounds

### Getting font, size and line height

`window.text_style() -> TextStyle` (`G/src/window.rs:3125`) returns the style inherited from ancestors (`.font_family(..)`, `.text_size(..)`, `.line_height(..)`, `.text_color(..)` on a parent `div`, `G/src/styled.rs:708, 538, 740, 514`). It is only meaningful during prepaint/paint; outside it is the default style.

- `TextStyle::font(&self) -> Font` (`G/src/style.rs:543`), fields `color: Hsla`, `font_size: AbsoluteLength`, ... (`:438-483`).
- `text_style.font_size.to_pixels(window.rem_size())` (`G/src/geometry.rs:3462`, `G/src/window.rs:3836`).
- `window.line_height() -> Pixels` (`G/src/window.rs:3899`), already rounded (`G/src/style.rs:554-556`).
- Or build a font directly: `gpui::font(family: impl Into<SharedString>) -> Font` (`G/src/text_system.rs:1276`), `.bold()`, `.italic()` (`:1288, :1294`). `Font { family, features, fallbacks, weight, style }` (`:1250-1267`).

### Measuring a cell

`window.text_system() -> &Rc<WindowTextSystem>` (`G/src/window.rs:3120`); `WindowTextSystem` derefs to `Arc<TextSystem>` (`G/src/text_system.rs:650-657`).

| Method | Location | Note |
| --- | --- | --- |
| `resolve_font(&self, font: &Font) -> FontId` | `text_system.rs:679` (window), `:354` | Falls back through a built-in stack that ends in "DejaVu Sans", "Arial" (`:264-276`); panics only if nothing resolves (`:628-637`). |
| `advance(&self, font_id, font_size: Pixels, ch: char) -> Result<Size<Pixels>>` | `:406` | **Use this for the cell width.** |
| `em_advance(font_id, font_size) -> Result<Pixels>` | `:444` | Advance of `m`; same value. |
| `ch_advance(font_id, font_size) -> Result<Pixels>` | `:458` | Advance of `0`. |
| `em_width(font_id, font_size) -> Result<Pixels>` | `:437` | **Not the cell width**: typographic bounds of `m`, narrower than the advance. |
| `ascent` / `descent` / `baseline_offset(font_id, font_size, line_height)` | `:480, :486, :491` | |

```rust
let text_style = window.text_style();
let font_size = text_style.font_size.to_pixels(window.rem_size());
let font_id = window.text_system().resolve_font(&text_style.font());
let cell_width = window.text_system()
    .advance(font_id, font_size, 'm')
    .map(|advance| advance.width)
    .unwrap_or(font_size * 0.6);
let line_height = window.line_height();
```

### Shaping and painting a row

```rust
// G/src/text_system.rs:784-790
pub fn shape_line(&self, text: SharedString, font_size: Pixels, runs: &[TextRun],
                  force_width: Option<Pixels>) -> ShapedLine
```

- `TextRun { len: usize /* utf-8 bytes */, font: Font, color: Hsla, background_color: Option<Hsla>, underline: Option<UnderlineStyle>, strikethrough: Option<StrikethroughStyle> }` (`:1186-1199`). Runs must cover the whole text.
- Text must not contain `\n` (debug assertion, `:791-794`).
- `force_width: Some(cell_width)` places glyph *n* at `n * cell_width`, but only when the shaped position is off by more than 1 px (`G/src/text_system/line_layout.rs:958-981`). RUN: with 8.4 px advances and a forced 9 px, index 1 stays at 8.4 px, index 10 is at 90 px.
- `ShapedLine::paint(&self, origin: Point<Pixels>, line_height: Pixels, align: TextAlign, align_width: Option<Pixels>, window: &mut Window, cx: &mut App) -> Result<()>` (`G/src/text_system/line.rs:107-115`). It paints glyphs, underlines and strikethroughs, **not** `background_color`.
- `ShapedLine::paint_background(..)` with the same arguments paints run backgrounds (`:158-166`).
- `ShapedLine::width()` (`:87`), `x_for_index(byte_index)`, `index_for_x(x)`, `closest_index_for_x(x)` (`line_layout.rs:297, :250, :267`). Do not use these for pixel-to-cell mapping; compute cells from `cell_width` (the 1 px tolerance above makes glyph positions deviate from the grid).

```rust
let run = TextRun {
    len: text.len(),
    font: text_style.font(),
    color: text_style.color,
    background_color: None,
    underline: None,
    strikethrough: None,
};
let shaped = window.text_system().shape_line(text, font_size, &[run], Some(geometry.cell_width));
let origin = point(bounds.origin.x, bounds.origin.y + geometry.line_height * row);
let _ = shaped.paint(origin, geometry.line_height, TextAlign::Left, None, window, cx);
```

`text` is a `SharedString` (`SharedString::from(String)`); skip empty rows.

### Backgrounds and selection

- `window.paint_quad(quad: PaintQuad)` (`G/src/window.rs:5493`).
- `fill(bounds: impl Into<Bounds<Pixels>>, background: impl Into<Background>) -> PaintQuad` (`:8867`); also `quad(..)` (`:8848`), `outline(bounds, border_color, BorderStyle)` (`:8879`).
- Colours: `rgb(hex: u32) -> Rgba` (`G/src/color.rs:14`), `rgba(hex) -> Rgba` (`:20`), `hsla(h, s, l, a) -> Hsla` (`:424`), `black()`, `white()` (`:434, :474`). `Rgba` and `Hsla` both convert into `Background` (`:950, :960`); `Hsla: From<Rgba>` (`:677`), so `let c: Hsla = rgb(0x264f78).into();`.
- `paint_quad` rounds each edge to device pixels separately (`G/src/window.rs:4021-4031`), so neighbouring quads with a shared fractional edge tile without seams. No need to round `cell_width`.
- Paint order is painter's order: background quad, selection quads, then text (RUN).
- Nothing clips to the element bounds by itself. Use `window.with_content_mask(Some(ContentMask { bounds }), |window| ..)` (`G/src/window.rs:4972`, `ContentMask` `:2839-2842`) or put the element in `div().overflow_hidden()`.

```rust
let origin = point(
    bounds.origin.x + geometry.cell_width * from,     // Pixels * usize is implemented
    bounds.origin.y + geometry.line_height * row,
);
let extent = size(geometry.cell_width * to.saturating_sub(from), geometry.line_height);
window.paint_quad(fill(Bounds::new(origin, extent), rgb(0x264f78)));
```

### Geometry helpers (`G/src/geometry.rs`)

- `Pixels(pub(crate) f32)` (`:2768`): the field is private. Use `px(f32)` (`:3849`), `p.as_f32()` (`:2881`), `f32::from(p)` (`:3008`), `.floor()`, `.round()`, `.ceil()` (`:2896-2914`).
- `Pixels / Pixels -> f32` (`:2770`), `Pixels * f32`, `Pixels * usize` (`:2798, :2814`), `Pixels / f32 -> Pixels` (derive).
- `Point { x, y }`, `point(x, y)` (`:86, :112`); `Size { width, height }`, `size(w, h)` (`:397, :426`); `Bounds { origin, size }` (`:724`), `Bounds::new`, `from_corners`, `top()/bottom()/left()/right()`, `contains(&point)`, `localize(&point) -> Option<Point>` (`:786, :822, :1328-1355, :1500, :1638`).

## 3. Mouse

### Registration

```rust
// G/src/window.rs:6443
pub fn on_mouse_event<Event: MouseEvent>(
    &mut self,
    listener: impl FnMut(&Event, DispatchPhase, &mut Window, &mut App) + 'static,
)
```

- Call during paint. Listeners live for one frame and are re-registered on every repaint.
- Listeners are **window-global**: each one is called for every event of its type, wherever the pointer is. Capture phase runs back to front, bubble phase front to back (`G/src/window.rs:6963-6984`). Filtering by position is the listener's job.
- `DispatchPhase::{Bubble, Capture}` (`:102-115`). Use `Bubble`.
- `cx.stop_propagation()` (`G/src/app.rs:3034`) stops later listeners; `window.prevent_default()` (`G/src/window.rs:4077`) suppresses defaults such as focus transfer.

### Hitboxes

- `Hitbox { id: HitboxId, bounds, content_mask, behavior }`, derefs to `bounds` (`G/src/window.rs:848-859`). `HitboxBehavior::{Normal, BlockMouse, BlockMouseExceptScroll}` (`:906-961`).
- `hitbox.is_hovered(window) -> bool` (`:878`): topmost-hit test, **and returns false while the last input was a key press** (`:800-809`, `:6612-6618`).
- `hitbox.should_handle_scroll(window) -> bool` (`:899`): use this for wheel events. RUN: after a keystroke, the scroll handler sees `is_hovered == false`, `should_handle_scroll == true`.
- `window.mouse_position()` (`:4124`), `window.modifiers()` (`:4163`).

### Event structs (`G/src/interactive.rs`)

| Type | Fields | Line |
| --- | --- | --- |
| `MouseDownEvent` | `button: MouseButton, position: Point<Pixels>, modifiers: Modifiers, click_count: usize, first_mouse: bool` | `:148-163` |
| `MouseUpEvent` | `button, position, modifiers, click_count` | `:185-197` |
| `MouseMoveEvent` | `position, pressed_button: Option<MouseButton>, modifiers`; `dragging()` is true for left | `:494-518` |
| `ScrollEvent` | `position, delta: ScrollDelta, modifiers, touch_phase: TouchPhase, source: ScrollSource`; `Default` | `:522-538` |
| `MouseExitEvent` | `position, pressed_button, modifiers` | `:687-694` |
| `MouseButton` | `Left, Right, Middle, Navigate(NavigationDirection)` | `:453-466` |
| `Modifiers` | `control, alt, shift, platform, function: bool`; `Modifiers::none()`, `::shift()`, `::control_shift()` | `G/src/platform/keystroke.rs:492-515, :545, :605, :630` |
| `ScrollDelta` | `Pixels(Point<Pixels>)`, `Lines(Point<f32>)`; `pixel_delta(line_height) -> Point<Pixels>` | `:575-580, :635` |

`ScrollWheelEvent` is a deprecated alias of `ScrollEvent` (`:541-542`); `on_scroll_wheel` is deprecated for `on_scroll` (`G/src/elements/div.rs:1083-1098`).

Scroll on Linux (SRC): X11 sends `ScrollDelta::Lines`, positive y for wheel-up (`L/src/linux/x11/client.rs:2570-2572, :2581-2602`). Wayland sends `Pixels` for continuous devices and `Lines` (3 per notch) for wheels (`L/src/linux/wayland/client.rs:2712-2749`, `L/src/linux/platform.rs:45`). With shift held the platform moves the delta to `x` and zeroes `y`. Positive `y` maps to `Terminal::scroll_display(+rows)`.

### Dragging beyond the element

`window.capture_pointer(hitbox_id)` exists (`G/src/window.rs:4134`) and makes that hitbox count as hovered, but **it does not work for a terminal**: hitbox ids are never reused (`:6288-6289`), every repaint gives the element a new id, and a drag repaints on every move. RUN (`capture_pointer_does_not_survive_a_redraw`): captured `HitboxId(1)`, listener hitbox in the next frames `HitboxId(3)`, `HitboxId(5)`, `is_hovered == false`.

What works (RUN, `drag_above_the_pane_scrolls_with_a_timer`): keep the drag state on the view and do not test the hitbox in the move and up listeners.

```rust
let hitbox = prepaint.hitbox.clone();
window.on_mouse_event({
    let view = self.view.clone();
    let hitbox = hitbox.clone();
    move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble
            && event.button == MouseButton::Left
            && hitbox.is_hovered(window)
        {
            view.update(cx, |view, cx| view.mouse_down(event, cx));
        }
    }
});
window.on_mouse_event({
    let view = self.view.clone();
    move |event: &MouseMoveEvent, phase, _window, cx| {
        // No hitbox test: a drag keeps going outside the element.
        if phase == DispatchPhase::Bubble && event.pressed_button == Some(MouseButton::Left) {
            view.update(cx, |view, cx| view.mouse_drag(event.position, cx));
        }
    }
});
window.on_mouse_event({
    let view = self.view.clone();
    move |event: &MouseUpEvent, phase, _window, cx| {
        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
            view.update(cx, |view, cx| view.mouse_up(event, cx));
        }
    }
});
window.on_mouse_event({
    let view = self.view.clone();
    move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
            view.update(cx, |view, cx| view.scroll(event, cx));
        }
    }
});
```

`view.mouse_drag` and `view.mouse_up` return early when `self.drag` is `None`, so moves that started elsewhere are ignored.

Pixel to cell:

```rust
let x = (position.x - geometry.bounds.origin.x).max(px(0.));
let y = (position.y - geometry.bounds.origin.y).max(px(0.));
let column = (x / geometry.cell_width).floor() as usize;                       // Pixels / Pixels = f32
let row = ((y / geometry.line_height).floor() as usize).min(screen_rows - 1);
// then: terminal.viewport_to_grid(row, column)
```

Positions outside the window arrive as plain coordinates (negative y above the top edge). The Linux backends forward motion with `pressed_button` set (`L/src/linux/wayland/client.rs:2480-2531`, `L/src/linux/x11/client.rs:1343-1389`). **UNVERIFIED**: whether X11 and the Wayland compositor keep delivering motion once a held pointer leaves the window. That needs the Xvfb run in probe step 4. Defensive rule: a `MouseMoveEvent` with `pressed_button == None` while a drag is active means the release was missed; end the drag.

### Repaint

- From a view: `cx.notify()` (`G/src/app/context.rs:216`). RUN: the next frame shows the new selection.
- From an element or listener without the entity: `cx.notify(window.current_view())` (`G/src/app.rs:3444`, `G/src/window.rs:6340`; `current_view` only during prepaint/paint).
- Whole window: `window.refresh()` (`G/src/window.rs:3031`).
- Per-frame animation: `window.request_animation_frame()` (`:3389`), `window.on_next_frame(callback)` (`:3369`).

## 4. Timers and async

- `cx.background_executor().timer(duration: Duration) -> Task<()>` (`G/src/executor.rs:200`).
- `Context<T>::spawn(&self, f: AsyncFn) -> Task<R>` with `AsyncFn: AsyncFnOnce(WeakEntity<T>, &mut AsyncApp) -> R + 'static` (`G/src/app/context.rs:225-229`). Written as an async closure: `cx.spawn(async move |this, cx| { .. })`. Compiles in edition 2021 (RUN).
- `Context<T>::spawn_in(&self, window: &Window, f)` with `AsyncFnOnce(WeakEntity<T>, &mut AsyncWindowContext) -> R` (`:649-652`).
- `App::spawn(&self, f)` with `AsyncFnOnce(&mut AsyncApp) -> R` (`G/src/app.rs:2712`); `Window::spawn(&self, cx: &App, f)` with `AsyncFnOnce(&mut AsyncWindowContext) -> R` (`G/src/window.rs:3417`).
- `WeakEntity<T>::update(&self, cx: &mut C, impl FnOnce(&mut T, &mut Context<T>) -> R) -> Result<R>` (`G/src/app/entity_map.rs:886`); `update_in(.., impl FnOnce(&mut T, &mut Window, &mut Context<T>) -> R) -> Result<R>` (`:902`). `Err` means the entity is gone.
- `AsyncApp::update(&self, f) -> R` returns the value directly, no `Result` (`G/src/app/async_context.rs:176`). `AsyncWindowContext::update(&mut self, f) -> Result<R>` (`:313`).
- `Task<T>` is cancelled when dropped; `.detach()` lets it run (`S/src/executor.rs:433-440, :610`). Keep the auto-scroll task in an `Option<Task<()>>` field and set it to `None` to stop.

```rust
if outside && self.autoscroll.is_none() {
    self.autoscroll = Some(cx.spawn(async move |this, cx| loop {
        cx.background_executor().timer(Duration::from_millis(50)).await;
        let keep_going = this
            .update(cx, |this, cx| this.autoscroll_tick(cx))   // scroll_display(±1), move head, cx.notify()
            .unwrap_or(false);
        if !keep_going {
            break;
        }
    }));
} else if !outside {
    self.autoscroll = None;
}
```

RUN: 50 ms after the pointer went above the pane one tick ran, 200 ms later five, none after mouse up.

## 5. Clipboard

- `ClipboardItem::new_string(text: String) -> Self` (`G/src/platform.rs:3384`); `item.text() -> Option<String>` (`:3418`), which is `None` for an empty string.
- `cx.write_to_clipboard(item: ClipboardItem)` (`G/src/app.rs:2122`), `cx.read_from_clipboard() -> Option<ClipboardItem>` (`:2088`). There is also `read_from_clipboard_async() -> Task<Result<Option<ClipboardItem>, ClipboardReadError>>` (`:2099`), meant for the web.
- Primary selection, only compiled on Linux/FreeBSD: `cx.read_from_primary() -> Option<ClipboardItem>` (`:2129`), `cx.write_to_primary(item)` (`:2136`).
- All of these are `&self` methods on `App`, reachable from `Context<T>` through deref.

Test platform (`G/src/platform/test/platform.rs:796-812`): clipboard and primary are two separate in-memory slots, per test app. RUN: mouse up wrote the primary slot and left the clipboard empty; ctrl-shift-c filled the clipboard.

Real backends (SRC):

- X11: primary via `ClipboardKind::Primary` (`L/src/linux/x11/client.rs:1836-1870`).
- Wayland: `write_to_primary` silently does nothing unless the compositor offers the primary-selection protocol, one of our windows has pointer or keyboard focus, and a press serial exists (`L/src/linux/wayland/client.rs:1459-1475`).

## 6. Keyboard: actions and bindings

```rust
actions!(terminal, [Copy, Paste]);          // G/src/action.rs:24-40, names "terminal::Copy", ...

pub fn init(cx: &mut App) {
    cx.bind_keys([                          // G/src/app.rs:2995
        KeyBinding::new("ctrl-shift-c", Copy, Some("Terminal")),
        KeyBinding::new("ctrl-shift-v", Paste, Some("Terminal")),
    ]);
}
```

- `KeyBinding::new<A: Action>(keystrokes: &'static str, action: A, context: Option<&str>) -> Self` (`G/src/keymap/binding.rs:35`); panics on a parse error. Grammar: `[ctrl-][alt-][shift-][cmd-|super-|win-][fn-]key`, several keystrokes separated by spaces (`G/src/platform/keystroke.rs:132-238`).
- On Linux a real ctrl+shift+c arrives as key `c` with `control` and `shift` set, so `"ctrl-shift-c"` matches (`L/src/linux/platform.rs:1543-1580`, SRC).
- `actions!` expands to `inventory::submit!` (`M/src/register_action.rs:41-43`). It compiles under `#![forbid(unsafe_code)]` (RUN). Two actions with the same full name panic at app start (`G/src/action.rs:53`).

View side:

```rust
impl Render for TerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus_handle)                 // G/src/elements/div.rs:811
            .key_context("Terminal")                         // :853
            .on_action(cx.listener(Self::copy))              // :1152, G/src/app/context.rs:241
            .on_action(cx.listener(Self::paste))
            .on_key_down(cx.listener(Self::key_down))        // :1179
            .font_family("DejaVu Sans Mono")
            .text_size(px(14.))
            .line_height(px(18.))
            .text_color(rgb(0xd0d4dc))
            .debug_selector(|| "terminal".into())            // :907-923
            .child(TerminalElement { view: cx.entity() })
    }
}

fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
    if let Some(text) = self.selected_text() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}
```

- `cx.focus_handle() -> FocusHandle` (`G/src/app.rs:3439`); `handle.focus(window, cx)`, `handle.is_focused(window)` (`G/src/window.rs:616, :621`); `window.focus(&handle, cx)` (`:3061`).
- `trait Focusable { fn focus_handle(&self, cx: &App) -> FocusHandle; }` (`:728-731`).
- A `div` with `track_focus` takes focus on mouse down by itself (`G/src/elements/div.rs:2885-2901`). RUN: after the first click the handle is focused. A child listener that calls `window.prevent_default()` suppresses this.
- Actions and key listeners only fire on the path from the focused node to the root. RUN (`keystrokes_need_focus`): without focus ctrl-shift-c does nothing.
- Bindings are matched before key listeners. A keystroke whose action was handled never reaches `on_key_down`; unbound keys (`a`, `ctrl-c`) do (`G/src/window.rs:7176-7200`, RUN).
- `KeyDownEvent { keystroke: Keystroke, is_held: bool, prefer_character_input: bool }` (`G/src/interactive.rs:25-35`); `Keystroke { modifiers: Modifiers, key: String, key_char: Option<String> }` (`G/src/platform/keystroke.rs:18-33`).
- App-wide handler without focus: `cx.on_action(|_: &Quit, cx| ..)` (`G/src/app.rs:3014`).

## 7. Testing

### Setup

`#[gpui::test]`, `TestAppContext` and `VisualTestContext` exist only with feature `test-support` (`G/src/app.rs:37-44`, `G/src/gpui.rs:91-94`, `G/Cargo.toml:73-82`). `crates/mimir-ui/Cargo.toml` already has it as a dev-dependency; the element itself needs `gpui = { workspace = true }` under `[dependencies]` as well.

`#[gpui::test] fn name(cx: &mut TestAppContext)`; `async fn` is also accepted (`M/src/test.rs:117-316`).

### `TestAppContext` (`G/src/app/test_context.rs`)

| Method | Line |
| --- | --- |
| `update<R>(&self, f: impl FnOnce(&mut App) -> R) -> R` | `:285` |
| `add_window_view<F, V>(&mut self, build_root_view: F) -> (Entity<V>, &mut VisualTestContext)` with `F: FnOnce(&mut Window, &mut Context<V>) -> V` | `:366` |
| `add_window<F, V>(&mut self, build_window: F) -> WindowHandle<V>` | `:298` |
| `open_window<F, V>(&mut self, window_size: Size<Pixels>, build_window: F) -> WindowHandle<V>` | `:321` |
| `executor(&self) -> BackgroundExecutor` | `:275` |
| `run_until_parked(&self)` | `:629` |
| `read_from_clipboard(&self) -> Option<ClipboardItem>`, `write_to_clipboard(&self, item)` | `:406, :400` |
| `simulate_window_resize(&self, window: AnyWindowHandle, size: Size<Pixels>)` | `:485` |

### `VisualTestContext` (derefs to `TestAppContext`, `:884-893`)

| Method | Line |
| --- | --- |
| `update<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R` | `:897` |
| `simulate_mouse_down(&mut self, position: Point<Pixels>, button: MouseButton, modifiers: Modifiers)` | `:981` |
| `simulate_mouse_move(&mut self, position, button: impl Into<Option<MouseButton>>, modifiers)` | `:967` |
| `simulate_mouse_up(&mut self, position, button, modifiers)` | `:997` |
| `simulate_click(&mut self, position, modifiers)` | `:1012` |
| `simulate_event<E: InputEvent>(&mut self, event: E)` (scroll, double click, ...) | `:1107` |
| `simulate_keystrokes(&mut self, keystrokes: &str)`, space-separated | `:956` |
| `simulate_input(&mut self, input: &str)` | `:962` |
| `dispatch_action<A: Action>(&mut self, action: A)` | `:919` |
| `simulate_modifiers_change(&mut self, modifiers)` | `:1029` |
| `simulate_resize(&self, size: Size<Pixels>)` | `:1045` |
| `debug_bounds(&mut self, selector: &'static str) -> Option<Bounds<Pixels>>` | `:1063` |
| `focus(&mut self, view: &Entity<V>)` for `V: Focusable` (trait `VisualContext`) | `:1304` |
| `run_until_parked(&self)` | `:914` |

Entities in tests: `view.read_with(cx, |view, app| ..)` (`G/src/app/entity_map.rs:571`), `view.update(cx, |view, cx| ..)` (`:578`), `view.update_in(cx, |view, window, cx| ..)` (`:605`).

Test-only `Window` helpers: `painted_quads() -> Vec<Quad>` (`G/src/window.rs:3571`), bounds in **scaled** pixels, `Quad { bounds, background, .. }` (`G/src/scene.rs:866-875`), `background.as_solid() -> Option<Hsla>` (`G/src/color.rs:912`). RUN: used to count the selection quads.

### Behaviour of the test platform

- Window from `add_window_view`: 1920 x 1080 logical pixels, scale factor 2.0 (`G/src/platform/test/display.rs:22`, `G/src/platform/test/window.rs:165-166`; RUN).
- A dirty window is redrawn at the end of every update or simulated event (`G/src/app.rs:2436-2450`). No manual draw call is needed.
- `simulate_keystrokes` and `simulate_event` run until parked themselves.
- `simulate_mouse_down` always sends `click_count: 1`. For a double click: `cx.simulate_event(MouseDownEvent { click_count: 2, .. })` (RUN).

### Time

- `cx.executor().advance_clock(duration)` (`G/src/executor.rs:215`) runs every timer due in that span, in order, with the tasks they wake (`S/src/test_scheduler.rs:452-488`).
- `run_until_parked()` does **not** move the clock (`G/src/platform/test/dispatcher.rs:76-78`, `S/src/test_scheduler.rs:261-265`; RUN). The doc comment at `G/src/executor.rs:225-230` says otherwise and is wrong for this version. A repeating timer therefore cannot hang a test.

### Text in tests: stub metrics

`#[gpui::test]` always builds the app with `NoopTextSystem` (`M/src/test.rs:164-167`, `G/src/platform/test/platform.rs:134-141`). No fonts are loaded. What it returns (`G/src/platform.rs:1719-1836`; RUN at 14 px):

| Query | Stub value | At 14 px |
| --- | --- | --- |
| `resolve_font` | always `FontId(1)`, any family | |
| `advance`, `em_advance`, `ch_advance` | `0.6 * font_size` (`1.2 *` for chars outside the BMP) | 8.400001 px |
| `em_width`, `ch_width` | `0.392 * font_size` | 5.488 px |
| `ascent` | `1.025 * font_size` | 14.35 px |
| `descent` | `-0.275 * font_size` (negative) | -3.85 px |
| `shape_line` | one glyph per `char`, 0.6 em apart; chars outside the BMP take two steps | 16 chars = 134.4 px |
| `all_font_names` | empty | |

Consequences:

- Metrics are deterministic and self-consistent, so pixel-to-cell tests work, but they say nothing about real fonts.
- Do not hard-code 8.4 in tests. Let the element store its geometry on the view during paint and read it back:

```rust
fn open(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext, Geometry) {
    cx.update(init);
    let (view, cx) = cx.add_window_view(|_window, cx| TerminalView::new(cx));
    let geometry = view.read_with(cx, |view, _| view.geometry).unwrap();
    (view, cx, geometry)
}

#[gpui::test]
fn drag_selects_and_copies(cx: &mut TestAppContext) {
    let (view, cx, geometry) = open(cx);
    cx.simulate_mouse_down(geometry.cell_center(0, 5), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(geometry.cell_center(1, 7), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(geometry.cell_center(1, 7), MouseButton::Left, Modifiers::none());

    let primary = cx.update(|_, cx| cx.read_from_primary());
    assert_eq!(primary.and_then(|item| item.text()).as_deref(), Some("176 abcdefghij\nline 177"));

    cx.simulate_keystrokes("ctrl-shift-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
        Some("176 abcdefghij\nline 177")
    );
}
```

- CJK characters inside the BMP count as one cell in the stub, emoji as two. Wide-character alignment cannot be tested with `#[gpui::test]`.

### Element bounds in tests

- `debug_selector` exists only on `InteractiveElement` (`div`); the recording function is `pub(crate)` (`G/src/window.rs:1105`). A custom element cannot register its own selector. Wrap it: `div().debug_selector(|| "terminal".into()).child(element)`, then `cx.debug_bounds("terminal")`. RUN: equals the element bounds when the div has no padding.
- Selectors are recorded only with `debug_assertions` plus `test-support` (`G/src/elements/div.rs:907`); otherwise the method is a no-op and `debug_bounds` returns `None`. `cargo test --release` would break such tests.
- The stored-geometry approach above avoids both limits.

### Real fonts and screenshots without a display (SRC, UNVERIFIED here)

- `TestAppContext::build_with_text_system(dispatcher, fn_name, Arc<dyn PlatformTextSystem>)` (`G/src/app/test_context.rs:161`), but the macro never calls it.
- `HeadlessAppContext::new(text_system)` and `::with_platform(text_system, asset_source, renderer_factory)`, `open_window(size, build_root)`, `advance_clock`, `update_window`, `capture_screenshot(window) -> Result<RgbaImage>` (`G/src/app/headless_app_context.rs:51, :65, :104, :143, :164, :177`).
- Linux text system: `gpui_renderer_wgpu::CosmicTextSystem::new(system_font_fallback: &str)` (`W/src/cosmic_text_system.rs:131`). Renderer: `gpui_platform::current_headless_renderer()` with `gpui_platform/test-support` (`P/src/gpui_platform.rs:108-128`).
- Not built in this workspace, so nothing of it was compiled or run. It needs `gpui_renderer_wgpu` as a direct dev-dependency, and the renderer needs a working wgpu adapter (lavapipe on the Pi).

## 8. Pitfalls and workarounds

1. **`capture_pointer` is useless across repaints** (section 3). Track the drag on the view; listeners are window-global anyway.
2. **`is_hovered()` is false after any key press** until the next mouse move or press. Wheel handlers must use `should_handle_scroll`; mouse-up handlers must not test hover at all.
3. **`em_width` is not the cell width.** Use `advance(font_id, size, 'm')`.
4. **`ShapedLine::paint` ignores `background_color`.** Paint cell backgrounds with `paint_quad` or call `paint_background`.
5. **`force_width` counts glyphs, not columns** (`G/src/text_system/line_layout.rs:958-981`, SRC). A row from `row_text` that contains a double-width character has fewer glyphs than columns, so everything after it is drawn one cell too far left, and `row_text` trims trailing blanks. For the probe with ASCII output this does not matter. For milestone 1, shape each run of equal-width cells separately at its own x origin. UNVERIFIED with real fonts.
6. **`Pixels` inner field is private**; see the helpers in section 2.
7. **No blanket clipping**; use a content mask or `overflow_hidden`.
8. **`run_until_parked` does not advance timers**; use `advance_clock`.
9. **Stub fonts in tests**; derive positions from the element's own geometry.
10. **Renames against older GPUI**: `ScrollEvent` (was `ScrollWheelEvent`), `on_scroll`. Spawn closures are `async move |this, cx| ..`, not `|this, cx| async move { .. }`. `AsyncApp::update` returns `R`. `cx.open_window(..)` returns `Task<Result<WindowHandle<V>>>` (`G/src/app.rs:1768-1772`).
11. **`KeyBinding::new` and `Keystroke::parse` want `&'static str`**. Bindings loaded from a settings file need `KeyBinding::load(keystrokes: &str, action: Box<dyn Action>, context_predicate, use_key_equivalents, action_input, cx)` (`G/src/keymap/binding.rs:51-58`, SRC).
12. **Wayland primary selection can be a silent no-op** (section 5). Acceptance tests for select-to-copy need a compositor with the primary-selection protocol.
13. **Pointer leaving the window during a drag** is compositor behaviour, UNVERIFIED (section 3).
14. Nothing Zed-specific is required. All of the above is in the published `gpui` crate; `gpui_platform` is only needed for `application()` in the binary.
15. **Text has no smaller min-content width than its whole line.** `StyledText` measures with `wrap_width` only for a known or definite width (`G/src/elements/text.rs:674-681`); asked for its min-content width it lays the text out in one line. A flex item that holds text therefore keeps its automatic minimum at the width of the whole sentence and runs past a narrow row instead of wrapping. Give such an item `.min_w_0()` (or a `max_w`), and wrap rows with `flex_wrap` so that it can take a line of its own (`page::form_row`, `page::beside`). Found on the page SSH on 22 December 2026, read from the source; the window tests in `tests/ssh_page_fit.rs` hold it.

## 9. What was not verified

- Anything on a real X11 or Wayland window: drag outside the window, real clipboard and primary selection, real key events, cursor style.
- Real font metrics (`CosmicTextSystem`), `HeadlessAppContext`, screenshots.
- Double-width characters with `force_width`.
