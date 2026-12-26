//! The part of the page "AI" about sessions the user restricted and no pane
//! shows (finding M-4 of the review of 26 December 2026).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{px, size, Modifiers, TestAppContext};
use mimir_core::access::{KeptLimit, SealedKind, Unconfirmed};
use mimir_core::seal::SealState;
use mimir_core::sets::{PANE_SETS_KIND, REVIEW};
use mimir_proto::control::Level;
use mimir_ui::ai_page::{
    self, file_stays_text, limit_text, unconfirmed_text, AiPage, AiPageEvent, AiState,
};

fn limit(session: &str) -> KeptLimit {
    KeptLimit {
        profile: Some("aa11aa11aa11aa11aa11aa11aa11aa11".to_owned()),
        host: Some("build-box".to_owned()),
        session: session.to_owned(),
        highest: Some(Level::Navigate),
        sets: Some(Vec::new()),
    }
}

/// Fails if a row is missing, or if its action lifts another session than the
/// one beside it. Narrow and wide.
#[gpui::test]
fn each_restricted_session_has_a_row_and_an_action_of_its_own(cx: &mut TestAppContext) {
    for width in [240., 1200.] {
        cx.update(ai_page::init);
        let only = limit("mimir-work");
        let state = AiState {
            enabled: true,
            socket: Some(PathBuf::from("/run/user/1000/mimir-rs/control.sock")),
            seals: Some(SealState::Open {
                rollback_checked: true,
            }),
            kept_limits: vec![only.clone()],
            ..AiState::default()
        };
        let (page, cx) = cx.add_window_view(|_, cx| AiPage::new(state.clone(), cx));
        let events: Rc<RefCell<Vec<AiPageEvent>>> = Rc::default();
        cx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&page, move |_, event: &AiPageEvent, _| {
                events.borrow_mut().push(event.clone());
            })
            .detach();
        });
        cx.simulate_resize(size(px(width), px(20_000.)));
        let row = cx.debug_bounds("ai-limit").expect("a row");
        let lift = cx.debug_bounds("ai-limit-lift").expect("its action");
        assert!(lift.right() <= row.right() && lift.left() >= row.left());
        cx.simulate_click(lift.center(), Modifiers::none());
        assert_eq!(
            *events.borrow(),
            [AiPageEvent::LimitLifted(Box::new(only))],
            "{width}"
        );

        let none = AiState {
            kept_limits: Vec::new(),
            ..state
        };
        page.update(cx, |page, cx| page.set_state(none, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("ai-limit").is_none());
    }
}

/// Fails if a row leaves out where the session is or what holds there.
#[test]
fn a_row_says_the_session_its_host_and_what_holds() {
    let said = limit_text(&limit("mimir-work"));
    for part in ["mimir-work", "build-box", "Level 2 at most", "No set is on"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    let here = KeptLimit {
        profile: None,
        host: None,
        highest: None,
        sets: Some(vec![
            (REVIEW.to_owned(), None),
            ("1".repeat(32), Some("mine".to_owned())),
        ]),
        ..limit("pane-1")
    };
    let said = limit_text(&here);
    assert!(said.contains("this machine") && said.contains("mine"));
    assert!(!said.contains("at most"), "{said}");
}

/// Finding M-2: "Delete" did nothing and said nothing.
///
/// Fails if the text leaves out the path or the reason.
#[test]
fn a_file_that_stays_is_named_with_the_reason() {
    let said = file_stays_text(Path::new("/data/pane_sets/x.json"), "permission denied");
    assert!(said.contains("/data/pane_sets/x.json") && said.contains("permission denied"));
    let all = Unconfirmed::new(
        SealedKind::PaneSetsUnread,
        PANE_SETS_KIND.to_owned(),
        PANE_SETS_KIND.to_owned(),
    );
    assert!(unconfirmed_text(&all).contains("directory"));
}
