//! The page "AI" as the window opens it, everything but the one switch
//! folded in (`docs/SPEC.md`, "Zwei Arten von Panes: offen und geschlossen",
//! "Oberfläche"): what has to be said there all the same.

use gpui::{px, size, Entity, TestAppContext, VisualTestContext};
use mimir_core::access::{SealedKind, Unconfirmed};
use mimir_ui::ai_page::{self, AiPage, AiState};

fn folded(cx: &mut TestAppContext, state: AiState) -> (Entity<AiPage>, &mut VisualTestContext) {
    cx.update(ai_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| AiPage::folded(state, cx));
    cx.simulate_resize(size(px(1200.), px(4000.)));
    cx.run_until_parked();
    (page, cx)
}

fn shown(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn waits() -> Unconfirmed {
    Unconfirmed::new(
        SealedKind::Profile,
        "0123456789abcdef0123456789abcdef".to_owned(),
        "Build box".to_owned(),
    )
}

/// Finding L5 of the review of `w-open`. The production change this fails
/// for: an entry that waits for the user's word being said inside the fold
/// alone, or the line standing there for nothing.
#[gpui::test]
fn what_waits_for_the_user_is_said_above_the_fold(cx: &mut TestAppContext) {
    let state = AiState {
        unconfirmed: vec![waits()],
        ..AiState::default()
    };
    let (page, cx) = folded(cx, state);
    assert!(shown(cx, "ai-open-waiting"));
    assert!(!shown(cx, "ai-access"), "the rest is folded in");
    // The way to an AI that only reads is said without a switch.
    assert!(shown(cx, "ai-open-read-only"));

    page.update(cx, |page, cx| page.set_state(AiState::default(), cx));
    cx.run_until_parked();
    assert!(!shown(cx, "ai-open-waiting"));
}

/// Finding M4 of the review of `w-open`: with the switch off the page said
/// that clients ask before every command, and they went on reading without a
/// question. The production change this fails for: a text that promises more
/// than holds, or the names in the line about reading being none the user
/// finds.
#[test]
fn the_page_says_what_off_means_and_how_an_ai_only_reads() {
    for (locale, nobody, unasked) in [
        ("en", "No AI client gets in", "without asking"),
        ("de", "Kein KI-Client kommt herein", "ohne Frage"),
    ] {
        let off = mimir_ui::text("ai.open_off", locale);
        assert!(off.contains(nobody), "{off}");
        let with_access = mimir_ui::text("ai.open_off_access", locale);
        assert!(with_access.contains(unasked), "{with_access}");
        let reads = mimir_ui::text("ai.open_read_only", locale);
        let preset = mimir_ui::text("preset.observe", locale);
        assert!(reads.contains(&preset), "{reads}");
    }
}
