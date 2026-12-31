//! What a button in the header of a pane says while the pointer rests on it
//! (`mimir_ui::workspace::button_hint`; docs/SPEC.md, "Panes"): what it
//! does, and the keys that do the same.

use mimir_ui::shortcuts;
use mimir_ui::workspace::button_hint::words;
use mimir_ui::workspace::HeaderButton;

/// Every button a header can show.
const BUTTONS: [HeaderButton; 6] = [
    HeaderButton::AgentPanel,
    HeaderButton::SplitRight,
    HeaderButton::SplitDown,
    HeaderButton::Zoom,
    HeaderButton::Minimize,
    HeaderButton::Close,
];

/// Found by the owner on 30 December 2026: the buttons that open a pane
/// were there, as signs, and nothing said what they are. Fails if a button
/// has no words, if two buttons say the same, or if a button names keys the
/// list of the shortcuts does not have.
#[test]
fn every_button_of_a_header_says_what_it_does_and_names_its_keys() {
    let mut said = Vec::new();
    for button in BUTTONS {
        let (does, keys) = words(button);
        assert!(
            !does.is_empty() && !does.starts_with("keys."),
            "{button:?}: {does}"
        );
        let keys = keys.unwrap_or_else(|| panic!("{button:?} names no keys"));
        let listed = shortcuts::all()
            .iter()
            .any(|shortcut| shortcuts::display(shortcut.keys) == keys);
        assert!(listed, "{button:?}: {keys} is no shortcut of the list");
        said.push(does);
    }
    said.sort();
    said.dedup();
    assert_eq!(said.len(), BUTTONS.len(), "{said:?}");
}

/// The two buttons that open a pane say so in the words of their keys.
#[test]
fn the_buttons_that_open_a_pane_say_so() {
    let right = mimir_ui::text("keys.split_right", "en");
    let below = mimir_ui::text("keys.split_down", "en");
    for locale in ["en", "de"] {
        for key in ["keys.split_right", "keys.split_down"] {
            let text = mimir_ui::text(key, locale);
            assert!(text.contains("Pane") || text.contains("pane"), "{text}");
        }
    }
    assert_ne!(right, below);
}
