//! The workspace: "open" or "closed" stands in the header of every pane and
//! is the control for it (`docs/SPEC.md`, "Zwei Arten von Panes: offen und
//! geschlossen", "Oberfläche"). Closing holds at one click; opening goes the
//! way every end of an isolation goes, with the bar and the user's yes.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::Widening;
use mimir_ui::ai_page::AiState;

fn says(setup: &mut Setup, state: AiState) {
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
}

fn word(setup: &mut Setup, pane: u64) -> Option<String> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.header_access(PaneId(pane))
    })
}

fn asked(setup: &mut Setup) -> Option<Widening> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked())
}

/// The second press of a double click on what was painted under this name.
fn second_press(setup: &mut Setup, name: &str) {
    let position = painted_at(setup, name).expect(name).center();
    setup.cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    setup.cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    setup.cx.run_until_parked();
}

/// The production change this fails for: a header without the word, one that
/// says "open" of a pane no AI reaches, or the word looking strong where
/// every command asks.
#[gpui::test]
fn every_header_says_open_or_closed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, access_on());
    let open = mimir_ui::text("tag.open", "en");
    for pane in [1, 2] {
        assert_eq!(word(&mut setup, pane), Some(open.clone()));
        assert!(painted_at(&mut setup, &format!("pane-open-{pane}")).is_some());
        assert!(painted_at(&mut setup, &format!("pane-simple-{pane}")).is_none());
    }
    // While commands run there unasked the same word is the strong one.
    says(
        &mut setup,
        AiState {
            open: true,
            auto_mode: [1].into(),
            ..access_on()
        },
    );
    assert_eq!(word(&mut setup, 1), Some(open.clone()));
    assert!(painted_at(&mut setup, "pane-simple-1").is_some());
    assert!(painted_at(&mut setup, "pane-open-1").is_none());
    assert!(painted_at(&mut setup, "pane-open-2").is_some());

    // Closed in another window, or held back by a seal: the reason stands
    // there, and nothing says "open".
    says(
        &mut setup,
        AiState {
            isolated_elsewhere: [1].into(),
            withheld_panes: [2].into(),
            ..access_on()
        },
    );
    for (pane, key) in [(1, "tag.isolated_elsewhere"), (2, "tag.withheld")] {
        assert_eq!(word(&mut setup, pane), Some(mimir_ui::text(key, "en")));
        assert!(painted_at(&mut setup, &format!("pane-open-{pane}")).is_none());
    }
}

/// The production change this fails for: closing that asks first, opening
/// that does not, or a double click that closes and asks to open at once.
#[gpui::test]
fn a_click_on_the_word_closes_at_once_and_opens_only_after_the_bar(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, access_on());
    let events = told(&mut setup);

    // Not the pane with the keyboard: the word is for its own pane.
    press(&mut setup, "pane-open-1");
    assert_eq!(isolated(&mut setup), [1]);
    assert_eq!(asked(&mut setup), None);
    assert_eq!(
        decided(&events),
        [WorkspaceEvent::Isolated {
            pane: PaneId(1),
            isolated: true
        }]
    );
    assert_eq!(word(&mut setup, 1), Some(ISOLATED_TAG.to_owned()));
    assert!(painted_at(&mut setup, "pane-open-1").is_none());

    // The second press of a double click lands on the new word: no wish.
    second_press(&mut setup, "pane-tag-1-0");
    assert_eq!(asked(&mut setup), None);

    press(&mut setup, "pane-tag-1-0");
    assert_eq!(isolated(&mut setup), [1], "not at one click");
    assert_eq!(
        asked(&mut setup),
        Some(Widening::IsolationLifted { pane: 1 })
    );
    confirm_lift(&mut setup);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert!(painted_at(&mut setup, "pane-open-1").is_some());
}

/// The production change this fails for: the press on the word being taken
/// for one on the header (the pane is dragged, zoomed or named, or gets the
/// keyboard).
#[gpui::test]
fn a_press_on_the_word_is_none_on_the_header(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, access_on());
    let active = setup.active();
    assert_eq!(active, Some(PaneId(2)));
    press(&mut setup, "pane-open-1");
    assert_eq!(setup.active(), active);
    let naming = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.naming(cx).map(|(pane, _)| pane)
    });
    assert_eq!(naming, None);
    // And no part of the name lies under the word.
    let chip = painted_at(&mut setup, "pane-open-2").expect("the word");
    let name = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.header_name_bounds(PaneId(2))
        })
        .expect("the name");
    assert!(name.right() <= chip.left() + px(1.), "{name:?} {chip:?}");
}

/// The production change this fails for: the entry of the menu acting on
/// the active pane instead of its own, or its words not following.
#[gpui::test]
fn the_menu_of_a_pane_closes_and_opens_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, access_on());
    let choose = |setup: &mut Setup| {
        let at = setup.grid(1).center();
        setup
            .cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        setup
            .cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        press(setup, "menu-isolation");
    };
    choose(&mut setup);
    assert_eq!(isolated(&mut setup), [1]);
    let closed = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(1)).expect("the pane");
        view.read(cx).closed_to_ai()
    });
    assert!(closed);
    choose(&mut setup);
    assert_eq!(isolated(&mut setup), [1], "not at one click");
    assert_eq!(
        asked(&mut setup),
        Some(Widening::IsolationLifted { pane: 1 })
    );
}

/// The production change this fails for: a narrow header losing the word, or
/// the word lying over a button.
#[gpui::test]
fn the_word_stands_at_every_width_and_takes_no_button(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, access_on());
    for width in [1800., 1200., 900., 640.] {
        setup.cx.simulate_resize(size(px(width), px(700.)));
        redraw(&mut setup);
        let header = setup.header_bounds(2);
        let chip =
            painted_at(&mut setup, "pane-open-2").unwrap_or_else(|| panic!("no word at {width}"));
        assert!(
            chip.left() >= header.left() - px(0.5) && chip.right() <= header.right() + px(0.5),
            "{chip:?} in {header:?} at {width}"
        );
        for shown in [
            HeaderButton::AgentPanel,
            HeaderButton::SplitRight,
            HeaderButton::SplitDown,
            HeaderButton::Zoom,
            HeaderButton::Minimize,
            HeaderButton::Close,
        ] {
            if let Some(place) = button(&mut setup, 2, shown) {
                assert!(
                    chip.right() <= place.left() + px(0.5),
                    "{shown:?} at {width}: {chip:?} over {place:?}"
                );
            }
        }
    }
}
