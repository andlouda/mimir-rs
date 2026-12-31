//! The band of the page "Overview" in German, in a narrow window beside the
//! sidebar.
//!
//! The language of the interface is one for the whole process, so this
//! file is a program of its own and every test in it runs in German. Do
//! not add a test here that wants English.

use gpui::{px, size, TestAppContext};
use mimir_ui::overview_page::{self, OverviewPage, OverviewRows, OverviewView};
use mimir_ui::theme::{self, TextSize, SIDEBAR_WIDTH};

#[path = "support/overview_band.rs"]
mod overview_band;

#[gpui::test]
fn the_name_of_the_page_stands_whole_in_german_too(cx: &mut TestAppContext) {
    rust_i18n::set_locale("de");
    cx.update(overview_page::init);
    for text_size in [14, 20] {
        let (_page, cx) = cx.add_window_view(|_window, cx| {
            OverviewPage::new(OverviewView::Terminals, OverviewRows::default(), cx)
        });
        let step = TextSize::from_pixels(text_size).expect("a step");
        cx.update(|window, _| theme::apply_text_size(step, window));
        cx.simulate_resize(size(px(640. - SIDEBAR_WIDTH), px(900.)));
        cx.run_until_parked();
        overview_band::holds_everything(cx, text_size, "de");
    }
}
