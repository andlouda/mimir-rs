//! What is seen, for every pair of Mimir's sixteen colours (docs/SPEC.md,
//! "Kopiert und gelesen wird, was zu sehen ist"; finding TB2-5 of the
//! second review of 25 December 2026). The palette is pastel: its colours
//! are nearly equally bright, and programs put one of them on another all
//! the time. Text counts as not seen only where its brightness and that
//! of what is behind it are less than 1.1 apart (the contrast of the
//! WCAG). The pairs for which that holds stand here by name, so that a
//! change of the palette or of the measure shows as a change of this
//! list, and somebody looks at it.

use mimir_term::{GridPoint, Terminal};

/// The names of the sixteen colours, in the order of their numbers.
const NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright black",
    "bright red",
    "bright green",
    "bright yellow",
    "bright blue",
    "bright magenta",
    "bright cyan",
    "bright white",
];

/// The pairs of two different colours that are not seen on each other, the
/// lower number first; it holds in both directions. Twelve of 120.
const NOT_SEEN: [(usize, usize); 12] = [
    // green, cyan and bright cyan among each other
    (2, 6),
    (2, 14),
    (6, 14),
    // yellow, white, bright green and bright yellow
    (3, 7),
    (3, 11),
    (7, 10),
    (7, 11),
    (10, 11),
    // blue, magenta, bright blue and bright magenta: an editor that
    // compares two files writes blue on magenta
    (4, 5),
    (4, 12),
    (5, 12),
    (12, 13),
];

/// The backgrounds on which ordinary text (the default colour) is not
/// seen: yellow alone.
const DEFAULT_NOT_SEEN_ON: [usize; 1] = [3];

/// The sequence that sets colour `index` as the colour of the text.
fn text(index: usize) -> String {
    match index {
        0..=7 => format!("\x1b[{}m", 30 + index),
        _ => format!("\x1b[{}m", 90 + index - 8),
    }
}

/// The sequence that sets colour `index` as the colour behind the text.
fn behind(index: usize) -> String {
    match index {
        0..=7 => format!("\x1b[{}m", 40 + index),
        _ => format!("\x1b[{}m", 100 + index - 8),
    }
}

/// Whether text written behind `colours` is seen: copied as it is.
fn seen(colours: &str) -> bool {
    let mut term = Terminal::new(20, 2, 0);
    term.feed(format!("{colours}text\x1b[0m").as_bytes());
    let copied = term.copy_between(GridPoint::new(0, 0), GridPoint::new(0, 19));
    match (copied.text.as_str(), copied.blanked) {
        ("text", 0) => true,
        ("", 4) => false,
        other => panic!("{colours:?}: neither seen nor unseen: {other:?}"),
    }
}

/// Fails if the measure or the palette changes what is seen of any pair.
#[test]
fn every_pair_of_the_sixteen_colours_is_seen_or_stands_on_the_list() {
    let mut not_seen = Vec::new();
    for (over, name) in NAMES.iter().enumerate() {
        for under in 0..16 {
            let is_seen = seen(&format!("{}{}", text(over), behind(under)));
            if over == under {
                assert!(!is_seen, "{} on itself", name);
            } else if !is_seen {
                not_seen.push((over, under));
            }
        }
    }
    // Both directions of every pair on the list, and nothing else.
    let mut expected: Vec<(usize, usize)> = NOT_SEEN
        .iter()
        .flat_map(|(low, high)| [(*low, *high), (*high, *low)])
        .collect();
    expected.sort_unstable();
    not_seen.sort_unstable();
    let named = |pairs: &[(usize, usize)]| -> Vec<String> {
        pairs
            .iter()
            .map(|(over, under)| format!("{} on {}", NAMES[*over], NAMES[*under]))
            .collect()
    };
    assert_eq!(named(&not_seen), named(&expected));
}

/// Fails if ordinary text stops being seen on a background of the palette,
/// or is seen on yellow after all.
#[test]
fn ordinary_text_is_seen_on_every_background_but_yellow() {
    let not_seen: Vec<usize> = (0..16).filter(|under| !seen(&behind(*under))).collect();
    assert_eq!(not_seen, DEFAULT_NOT_SEEN_ON);
}

/// Every colour of the palette is seen on the ground of the pane, the
/// palette's black included (1.27).
#[test]
fn every_colour_is_seen_on_the_ground_of_the_pane() {
    for (over, name) in NAMES.iter().enumerate() {
        assert!(seen(&text(over)), "{}", name);
    }
    assert!(seen(""), "ordinary text");
}
