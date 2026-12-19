//! The page about AI: it says what is there, and switches nothing as long
//! as nothing is there to switch.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualContext, VisualTestContext};
use mimir_ui::ai_page::{self, AiInfo, AiPage, AiPageEvent, LEVELS};

type Events = Rc<RefCell<Vec<AiPageEvent>>>;

fn open(cx: &mut TestAppContext, info: AiInfo) -> (Entity<AiPage>, &mut VisualTestContext, Events) {
    cx.update(ai_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| AiPage::new(info, cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &AiPageEvent, _| {
            events.borrow_mut().push(*event)
        })
        .detach();
    });
    (page, cx, events)
}

#[gpui::test]
fn the_page_lists_the_four_levels_from_the_lowest(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, AiInfo::default());

    assert!(cx.debug_bounds("ai-page").is_some());
    let mut last_bottom = None;
    for number in 1..=4 {
        let selector: &'static str = Box::leak(format!("ai-level-{number}").into_boxed_str());
        let row = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no row for level {number}"));
        if let Some(bottom) = last_bottom {
            assert!(
                row.top() >= bottom,
                "level {number} stands below the one before"
            );
        }
        last_bottom = Some(row.bottom());
    }
}

#[test]
fn reading_and_navigating_are_on_by_default_and_nothing_that_types_is() {
    let on: Vec<u8> = LEVELS
        .iter()
        .filter(|level| level.on_by_default)
        .map(|level| level.number)
        .collect();

    assert_eq!(on, [1, 2]);
    assert_eq!(LEVELS.map(|level| level.number), [1, 2, 3, 4]);
}

#[gpui::test]
fn every_text_of_the_page_exists_in_german_and_english(_cx: &mut TestAppContext) {
    let mut keys: Vec<&str> = vec![
        "ai.title",
        "ai.state",
        "ai.built_in",
        "ai.central_agent",
        "ai.outside",
        "ai.not_built",
        "ai.outside_off",
        "ai.outside_test",
        "ai.state_hint",
        "ai.levels",
        "ai.default_on",
        "ai.default_off",
        "ai.rules",
        "ai.rule_core",
        "ai.rule_data",
        "ai.rule_isolated",
        "ai.rule_audit",
    ];
    for level in &LEVELS {
        keys.push(level.name);
        keys.push(level.allows);
    }
    for key in keys {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(
                text != key && !text.is_empty(),
                "{key} is missing in {locale}"
            );
        }
    }
}

#[gpui::test]
fn the_way_back_and_escape_ask_for_the_panes(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, AiInfo::default());

    let back = cx
        .debug_bounds("ai-back")
        .expect("the way back was painted");
    cx.simulate_click(back.center(), Modifiers::none());
    assert_eq!(*events.borrow(), [AiPageEvent::Closed]);

    cx.focus(&page);
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [AiPageEvent::Closed, AiPageEvent::Closed]);
}

#[gpui::test]
fn the_page_says_whether_the_test_interface_is_open(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, AiInfo::default());
    assert!(!page.read_with(cx, |page, _| page.info().test_interface));
    let before = cx.debug_bounds("ai-outside").expect("the row was painted");

    page.update(cx, |page, cx| {
        page.set_info(
            AiInfo {
                test_interface: true,
            },
            cx,
        )
    });

    assert!(page.read_with(cx, |page, _| page.info().test_interface));
    // The longer text takes at least the room of the short one.
    let after = cx.debug_bounds("ai-outside").expect("the row was painted");
    assert!(after.size.height >= before.size.height);
}

#[gpui::test]
fn the_page_paints_no_background(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, AiInfo::default());
    let page = cx.debug_bounds("ai-page").expect("the page was painted");

    let largest = cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .map(|quad| quad.bounds.size.height.0 / scale)
            .fold(0., f32::max)
    });

    // Every large area costs time on each key press when the window is
    // drawn in software: the page has lines and text, nothing behind them.
    assert!(largest < f32::from(page.size.height) / 4., "{largest}");
}
