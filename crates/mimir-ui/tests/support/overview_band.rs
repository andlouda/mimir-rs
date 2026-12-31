// What the band of the page "Overview" holds in a narrow window
// (`docs/UI-SEITEN.md`). The language of the interface is one for the whole
// process, so two programs of tests share this: `overview_page.rs` in English
// and `overview_page_de.rs` in German.

use gpui::{px, Bounds, Pixels, VisualTestContext};
use mimir_ui::theme;

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(name)
}

/// How wide a text of so many characters is in the type of the page at
/// this scale. The text system of the tests gives every character of the
/// terminal's type six tenths of the size of the type, as the real one
/// does within a hundredth.
fn text_width(characters: usize, scale: f32) -> f32 {
    characters as f32 * 0.6 * theme::TEXT_SIZE * scale
}

/// The window is 640 pixels wide and the sidebar is shown: the page has what
/// is left. The name of the page is whole in the language that is shown, and
/// the band takes a second row for the actions rather than cutting it.
pub fn holds_everything(cx: &mut VisualTestContext, text_size: u32, locale: &str) {
    let scale = cx.update(|window, _| theme::scale(window));
    let band = bounds(cx, "overview-band").expect("the band");
    let title = bounds(cx, "overview-title").expect("the name of the page");
    let needed = text_width(
        mimir_ui::text("overview.title", locale).chars().count(),
        scale,
    );
    assert!(
        f32::from(title.size.width) >= needed - 0.5,
        "size {text_size}: the name has {:?}, it needs {needed}",
        title.size.width
    );
    // Every action of the band is whole and inside it, and none lies
    // over the name.
    for (part, characters) in [
        ("overview-view-terminals", "overview.view_terminals"),
        ("overview-view-agents", "overview.view_agents"),
        ("overview-back", "overview.back"),
    ] {
        let action = bounds(cx, part).unwrap_or_else(|| panic!("{part}"));
        let shown = mimir_ui::text(characters, locale).chars().count();
        assert!(
            f32::from(action.size.width) >= text_width(shown, scale) - 0.5,
            "size {text_size}: {part} is cut: {action:?}"
        );
        assert!(
            action.left() >= band.left()
                && action.right() <= band.right() + px(0.5)
                && action.top() >= band.top()
                && action.bottom() <= band.bottom() + px(0.5),
            "size {text_size}: {part} {action:?} in {band:?}"
        );
        let apart = action.left() >= title.right()
            || action.top() >= title.bottom()
            || action.bottom() <= title.top();
        assert!(apart, "size {text_size}: {part} {action:?} over {title:?}");
    }
    // The table starts under the band, however high it got.
    let head = bounds(cx, "overview-head").expect("the names of the columns");
    assert!(head.top() >= band.bottom() - px(1.));
}
