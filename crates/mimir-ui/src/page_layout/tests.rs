//! What the layout of a page decides without a window.

use super::*;

// Fails when a threshold is compared the wrong way round or the scale
// of the text is left out.
#[test]
fn the_step_follows_the_width_and_the_size_of_the_text() {
    for scale in [1., 20. / 14.] {
        for (from, below, at) in [
            (MEDIUM_FROM, WidthStep::Narrow, WidthStep::Medium),
            (SECTIONS_FROM, WidthStep::Medium, WidthStep::Wide),
            (WIDE_FROM, WidthStep::Wide, WidthStep::VeryWide),
        ] {
            assert_eq!(WidthStep::of(from * scale - 1., scale), below);
            assert_eq!(WidthStep::of(from * scale, scale), at);
        }
    }
    assert_eq!(WidthStep::of(0., 1.), WidthStep::Narrow);
}

#[test]
fn a_wider_step_puts_more_side_by_side_and_never_less() {
    let steps = [
        WidthStep::Narrow,
        WidthStep::Medium,
        WidthStep::Wide,
        WidthStep::VeryWide,
    ];
    let beside = steps.map(|step| {
        [
            step.cells_beside(),
            step.sections_beside(),
            step.notes_beside(),
        ]
        .into_iter()
        .filter(|beside| *beside)
        .count()
    });
    assert_eq!(beside, [0, 1, 2, 3]);
}

#[test]
fn the_scale_of_room_grows_by_half_at_least() {
    let scale = [LINE_GAP, PARAGRAPH_GAP, ENTRY_GAP, SECTION_GAP];
    for pair in scale.windows(2) {
        assert!(pair[1] >= 1.5 * pair[0], "{pair:?}");
    }
}

#[test]
fn the_section_that_is_read_is_the_last_one_that_started() {
    let starts = [0., 400., 900.];
    assert_eq!(section_at(&starts, 0., 50.), 0);
    assert_eq!(section_at(&starts, 349., 50.), 0);
    assert_eq!(section_at(&starts, 350., 50.), 1);
    assert_eq!(section_at(&starts, 5000., 50.), 2);
    assert_eq!(section_at(&[], 10., 50.), 0);
}

#[test]
fn a_jump_never_scrolls_past_the_end() {
    assert_eq!(scrolled_to(300., 1000.), 300.);
    assert_eq!(scrolled_to(1300., 1000.), 1000.);
    assert_eq!(scrolled_to(300., 0.), 0.);
}

#[test]
fn an_explanation_puts_away_only_what_its_text_marks() {
    let text = "What it is. ‖How it is made. ‖What it never gives.";
    assert_eq!(in_short(text).unwrap(), "What it is. What it never gives.");
    assert_eq!(
        whole(text),
        "What it is. How it is made. What it never gives."
    );
    assert_eq!(in_short("One. ‖Two."), Some("One.".to_owned()));
    assert_eq!(in_short("One. Two."), None);
}

// Fails when a name opens another explanation than its own, or the key
// for all of them leaves some the other way round.
#[test]
fn one_explanation_opens_alone_and_the_key_opens_all() {
    let mut layout = PageLayout::new(&ScrollHandle::new());
    assert!(!layout.is_open("a"));
    layout.toggle("a");
    assert!(layout.is_open("a") && !layout.is_open("b"));
    layout.toggle_all();
    assert!(layout.is_open("a") && layout.is_open("b"));
    layout.toggle("a");
    assert!(!layout.is_open("a") && layout.is_open("b"));
    layout.toggle_all();
    assert!(!layout.is_open("a") && !layout.is_open("b"));
}

#[test]
fn tab_after_a_jump_leads_into_the_section_and_back_out_of_it() {
    // The band, then blocks 1, 4 and 6.
    let order = [(0, None), (1, Some(1)), (2, Some(4)), (3, Some(6))];
    let to =
        |block, forward| landing_stop(&order, |stop| stop.1, block, forward).map(|stop| stop.0);
    assert_eq!((to(4, true), to(4, false)), (Some(2), Some(1)));
    assert_eq!((to(5, true), to(5, false)), (Some(3), Some(2)));
    // Nothing to press in the last section.
    assert_eq!((to(7, true), to(7, false)), (None, Some(3)));
}

#[test]
fn a_jump_before_the_first_frame_goes_nowhere() {
    let mut layout = PageLayout::new(&ScrollHandle::new());
    layout.jump_to(3);
    layout.section("One".to_owned(), 0);
    layout.section("Two".to_owned(), 4);
    layout.jump_to(1);
    assert_eq!(layout.take_landing(), None);
    assert_eq!(layout.current(), 0);
}
