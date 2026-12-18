//! Probe 7 from milestone 0: does `#[gpui::test]` run in `cargo test` without
//! a display server? Result and decision are in docs/PROBE-RESULTS.md.

use gpui::{
    div, point, prelude::*, px, Context, Modifiers, MouseButton, MouseDownEvent, TestAppContext,
    Window,
};

struct ClickCounter {
    clicks: usize,
}

impl Render for ClickCounter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                    this.clicks += 1;
                    cx.notify();
                }),
            )
            .child(format!("clicks: {}", self.clicks))
    }
}

#[gpui::test]
fn simulated_click_reaches_a_view(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, _| ClickCounter { clicks: 0 });

    view.read_with(cx, |view, _| assert_eq!(view.clicks, 0));

    cx.simulate_click(point(px(10.0), px(10.0)), Modifiers::default());
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert_eq!(view.clicks, 1));

    cx.simulate_click(point(px(20.0), px(30.0)), Modifiers::default());
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert_eq!(view.clicks, 2));
}
