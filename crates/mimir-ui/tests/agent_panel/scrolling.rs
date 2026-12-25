//! What stays in view when content arrives and when the user scrolls.

use super::*;

#[gpui::test]
fn the_newest_answer_is_in_view_when_content_arrives(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));

    let turns = bounds(cx, "agent-panel-turns");
    let newest = bounds(cx, "agent-panel-turn-79");
    assert!(
        near(newest.bottom(), turns.bottom()),
        "the newest turn ends at {:?}, the list at {:?}",
        newest.bottom(),
        turns.bottom()
    );
    assert!(
        !shown(cx, "agent-panel-turn-0"),
        "the oldest is out of view"
    );
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
}

#[gpui::test]
fn new_content_keeps_the_end_in_view_while_the_user_is_there(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));

    // A turn arrives, then the last turn gets longer.
    let mut content = long(40);
    content.turns.push(user("One more question"));
    show(&panel, cx, content.clone());
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-80").bottom(),
        turns.bottom()
    ));

    content.turns.push(agent(vec![tool("Bash", "cargo test")]));
    show(&panel, cx, content.clone());
    assert!(near(
        bounds(cx, "agent-panel-turn-81").bottom(),
        turns.bottom()
    ));

    content.turns[81].parts.push(text(
        "The tests pass.\n\nHere is what I changed:\n\n- the parser\n- its tests\n",
    ));
    show(&panel, cx, content);
    assert!(near(
        bounds(cx, "agent-panel-turn-81").bottom(),
        turns.bottom()
    ));
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
}

#[gpui::test]
fn nothing_moves_under_a_user_who_scrolled_up_and_a_marker_leads_to_the_end(
    cx: &mut TestAppContext,
) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));

    wheel(cx, 150.);
    assert!(!follows(&panel, cx));
    // The marker is there as soon as the list does not show its end. It
    // does not say that something is new: nothing is.
    assert!(shown(cx, "agent-panel-newer"));
    assert!(!panel.read_with(cx, |panel, _| panel.has_newer()));

    let painted = painted_turns(cx, 80);
    let read = *painted.first().expect("some turn is in view");
    assert!(
        !painted.contains(&79),
        "the list was scrolled up: {painted:?}"
    );
    let before = bounds(cx, &format!("agent-panel-turn-{read}"));

    // More arrives: a new turn, and then that turn gets longer.
    let mut content = long(40);
    content.turns.push(says("Something new."));
    show(&panel, cx, content.clone());
    content.turns[80].parts.push(text("And more of it."));
    show(&panel, cx, content);

    assert_eq!(bounds(cx, &format!("agent-panel-turn-{read}")), before);
    assert!(!shown(cx, "agent-panel-turn-80"), "the new turn is below");
    assert!(panel.read_with(cx, |panel, _| panel.has_newer()));

    // The marker leads to the end, and the list stays there from then on.
    click(cx, "agent-panel-newer");
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-80").bottom(),
        turns.bottom()
    ));
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
    assert!(!panel.read_with(cx, |panel, _| panel.has_newer()));
}

#[gpui::test]
fn the_end_key_goes_to_the_newest(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    wheel(cx, 300.);
    assert!(!shown(cx, "agent-panel-turn-79"));

    // Without the keyboard the key is not the panel's.
    cx.simulate_keystrokes("end");
    assert!(!shown(cx, "agent-panel-turn-79"));

    cx.focus(&panel);
    cx.simulate_keystrokes("end");

    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-79").bottom(),
        turns.bottom()
    ));
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
}

#[gpui::test]
fn a_list_scrolled_back_to_its_end_follows_again(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    wheel(cx, 120.);
    assert!(!follows(&panel, cx));

    wheel(cx, -10_000.);

    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
    let mut content = long(40);
    content.turns.push(says("Something new."));
    show(&panel, cx, content);
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-80").bottom(),
        turns.bottom()
    ));
}

#[gpui::test]
fn the_page_keys_read_on_without_a_pointer(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    cx.focus(&panel);

    cx.simulate_keystrokes("pageup");
    assert!(!follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-turn-79"));
    assert!(shown(cx, "agent-panel-newer"));

    cx.simulate_keystrokes("home");
    assert!(shown(cx, "agent-panel-turn-0"));
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(bounds(cx, "agent-panel-turn-0").top(), turns.top()));

    cx.simulate_keystrokes("end");
    assert!(shown(cx, "agent-panel-turn-79"));
    assert!(follows(&panel, cx));
}

#[gpui::test]
fn content_of_another_session_starts_at_its_end(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    wheel(cx, 300.);
    assert!(!follows(&panel, cx));

    // Another first turn: this is not the session that was shown.
    let mut other = long(30);
    other.turns[0] = user("Another question altogether");
    show(&panel, cx, other);

    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-59").bottom(),
        turns.bottom()
    ));

    // And so is the same conversation in another place.
    wheel(cx, 300.);
    assert!(!follows(&panel, cx));
    let mut moved = long(30);
    moved.turns[0] = user("Another question altogether");
    moved.place = "other-host ~/src/project".to_owned();
    show(&panel, cx, moved);
    assert!(follows(&panel, cx));
}

#[gpui::test]
fn two_thousand_turns_build_only_what_is_seen(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(1000));

    assert!(shown(cx, "agent-panel-turn-1999"), "the newest is in view");
    assert!(!shown(cx, "agent-panel-turn-0"));
    assert!(!shown(cx, "agent-panel-turn-1000"));
    // What is in view and a little around it, not the session.
    let built = panel.read_with(cx, |panel, _| panel.turns_built());
    assert!((1..200).contains(&built), "{built} turns were built");

    // The numbers of links count through the whole session all the same.
    let mut content = long(1000);
    content.turns[3] = says("See <https://example.org/early>.");
    content.turns.push(says("See <https://example.org/late>."));
    show(&panel, cx, content);
    assert_eq!(
        links(&panel, cx),
        ["https://example.org/early", "https://example.org/late"]
    );
    assert!(shown(cx, "agent-panel-link-1"));
    assert!(!shown(cx, "agent-panel-link-0"));
    let built = panel.read_with(cx, |panel, _| panel.turns_built());
    assert!((1..200).contains(&built), "{built} turns were built");
}
