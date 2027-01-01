//! The list of keyboard shortcuts, and how keys are written for the user.

use std::collections::{BTreeMap, BTreeSet};

use mimir_ui::shortcuts::{all, display, display_in, Scope};

/// The entries of a locale file: one `key: "text"` per line.
fn entries(locale: &str) -> BTreeMap<String, String> {
    let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
    let content = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    content
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (key, text) = line
                .split_once(": ")
                .unwrap_or_else(|| panic!("{path}: not `key: text`: {line}"));
            (key.to_owned(), text.trim().trim_matches('"').to_owned())
        })
        .collect()
}

/// The keys of the shortcuts of one scope, in the order of the list.
fn keys_in(scope: Scope) -> Vec<&'static str> {
    all()
        .iter()
        .filter(|shortcut| shortcut.scope == scope)
        .map(|shortcut| shortcut.keys)
        .collect()
}

/// Keys as they are written in German and in English.
fn written(keys: &str) -> (String, String) {
    (display_in(keys, "de"), display_in(keys, "en"))
}

fn both(german: &str, english: &str) -> (String, String) {
    (german.to_owned(), english.to_owned())
}

#[test]
fn the_list_holds_the_shortcuts_of_the_window_of_a_pane_of_the_sidebar_and_of_the_panel() {
    assert_eq!(
        keys_in(Scope::Window),
        [
            "ctrl-shift-d",
            "ctrl-shift-e",
            "ctrl-shift-w",
            "ctrl-shift-m",
            "ctrl-shift-o",
            "ctrl-shift-z",
            "ctrl-shift-r",
            "ctrl-shift-left",
            "ctrl-shift-right",
            "ctrl-shift-up",
            "ctrl-shift-down",
            "ctrl-shift-1",
            "alt-1",
            // The next and the previous tab of the strip of the agents (30
            // December 2026).
            "ctrl-shift-pagedown",
            "ctrl-shift-pageup",
            "ctrl-shift-b",
            "ctrl-shift-p",
            "ctrl-shift-i",
            // The one switch "AI may work", and everything off at once (30
            // and 31 December 2026). Ctrl+Shift+X, simple AI commands
            // unasked, went with it.
            "ctrl-shift-t",
            "ctrl-shift-alt-t",
            // The page "Verlauf" of the active pane (22 December 2026).
            "ctrl-shift-h",
            "ctrl-shift-y",
            "ctrl-shift-n",
            // Brings the hidden questions back (1 January 2027).
            "ctrl-shift-alt-j",
            // Closes the message that is shown first (30 December 2026).
            "ctrl-shift-j",
            "ctrl-shift-s",
            "ctrl-shift-k",
            "ctrl-shift-l",
            // The page "Sessions": the earlier sessions of Claude Code (24
            // December 2026).
            "ctrl-shift-g",
            "ctrl-,",
            "escape",
        ]
    );
    assert_eq!(
        keys_in(Scope::Pane),
        [
            "ctrl-shift-c",
            "ctrl-shift-v",
            "ctrl-shift-f",
            "ctrl-shift-f10",
            "shift-pageup",
            "shift-pagedown",
        ]
    );
    assert_eq!(
        keys_in(Scope::Sidebar),
        // Alt+Up and Alt+Down move the folder under the cursor (21 December
        // 2026, with dragging in the sidebar).
        ["up", "down", "enter", "left", "right", "delete", "escape", "alt-up", "alt-down"]
    );
    // The agent panel: walking its links and copy actions, reading on,
    // copying, the way back to the pane, and the way out last.
    assert_eq!(
        keys_in(Scope::AgentPanel),
        [
            "tab",
            "shift-tab",
            "enter",
            "end",
            "pageup",
            "pagedown",
            "ctrl-shift-c",
            "ctrl-shift-a",
            "ctrl-shift-left",
            "escape",
        ]
    );
}

#[test]
fn the_list_says_how_the_keyboard_gets_into_the_agent_panel_and_back() {
    // The key for the pane on the right leads on into the panel, so its
    // line says so; the key that leads back is listed with the keys of the
    // panel, because it does that only there.
    let into = all()
        .iter()
        .find(|shortcut| shortcut.keys == "ctrl-shift-right")
        .expect("the key for the right is listed");
    assert_eq!(
        (into.label, into.scope),
        ("keys.focus_right", Scope::Window)
    );
    let back = all()
        .iter()
        .find(|shortcut| shortcut.label == "keys.agent_panel_back")
        .expect("the way back is listed");
    assert_eq!(
        (back.keys, back.scope),
        ("ctrl-shift-left", Scope::AgentPanel)
    );

    for (key, in_german, in_english) in [
        (
            "keys.focus_right",
            "Tastatur an das Pane rechts, danach in das Agent-Panel",
            "Keyboard to the pane on the right, then into the agent panel",
        ),
        (
            "keys.agent_panel_back",
            "Tastatur zurück an das Pane",
            "Keyboard back to the pane",
        ),
    ] {
        assert_eq!(mimir_ui::text(key, "de"), in_german);
        assert_eq!(mimir_ui::text(key, "en"), in_english);
    }
}

#[test]
fn every_shortcut_belongs_to_a_scope_the_page_lists() {
    assert_eq!(
        Scope::ALL,
        [
            Scope::Window,
            Scope::Pane,
            Scope::Sidebar,
            Scope::AgentPanel
        ]
    );
    let listed: usize = Scope::ALL
        .into_iter()
        .map(|scope| keys_in(scope).len())
        .sum();
    assert_eq!(listed, all().len());
}

#[test]
fn the_shortcuts_of_a_scope_stand_together_in_the_order_of_the_page() {
    let place = |scope: Scope| match scope {
        Scope::Window => 0,
        Scope::Pane => 1,
        Scope::Sidebar => 2,
        Scope::AgentPanel => 3,
    };

    let places: Vec<u8> = all().iter().map(|shortcut| place(shortcut.scope)).collect();

    assert!(
        places.windows(2).all(|pair| pair[0] <= pair[1]),
        "window, then pane, then sidebar, then agent panel: {places:?}"
    );
}

#[test]
fn every_shortcut_says_what_it_does_in_german_and_english() {
    let files = [("de", entries("de")), ("en", entries("en"))];

    for shortcut in all() {
        for (locale, file) in &files {
            let in_file = file
                .get(shortcut.label)
                .unwrap_or_else(|| panic!("{locale}.yml has no {}", shortcut.label));
            assert!(!in_file.is_empty(), "{locale}: {} is empty", shortcut.label);
            // A key without a text comes back as the key itself.
            let text = mimir_ui::text(shortcut.label, locale);
            assert_ne!(text, shortcut.label, "{locale}");
            assert_eq!(&text, in_file, "{locale}: {}", shortcut.label);
        }
    }
}

#[test]
fn no_two_shortcuts_of_a_scope_have_the_same_keys() {
    for scope in Scope::ALL {
        let keys = keys_in(scope);
        let different: BTreeSet<&str> = keys.iter().copied().collect();

        assert_eq!(different.len(), keys.len(), "{scope:?}: {keys:?}");
    }
}

#[test]
fn modifiers_are_named_in_the_language_and_a_letter_is_written_large() {
    assert_eq!(
        written("ctrl-shift-d"),
        both("Strg+Umschalt+D", "Ctrl+Shift+D")
    );
    assert_eq!(written("alt-x"), both("Alt+X", "Alt+X"));
    assert_eq!(written("super-q"), both("Super+Q", "Super+Q"));
    // A letter alone, a digit, and a function key.
    assert_eq!(written("d"), both("D", "D"));
    assert_eq!(
        written("ctrl-shift-1"),
        both("Strg+Umschalt+1", "Ctrl+Shift+1")
    );
    assert_eq!(written("f5"), both("F5", "F5"));
    // A modifier alone is a key like any other.
    assert_eq!(written("shift"), both("Umschalt", "Shift"));
}

#[test]
fn the_arrow_keys_are_arrows_in_every_language() {
    assert_eq!(
        written("ctrl-shift-left"),
        both("Strg+Umschalt+\u{2190}", "Ctrl+Shift+\u{2190}")
    );
    assert_eq!(
        written("ctrl-shift-right"),
        both("Strg+Umschalt+\u{2192}", "Ctrl+Shift+\u{2192}")
    );
    assert_eq!(
        written("ctrl-shift-up"),
        both("Strg+Umschalt+\u{2191}", "Ctrl+Shift+\u{2191}")
    );
    assert_eq!(
        written("ctrl-shift-down"),
        both("Strg+Umschalt+\u{2193}", "Ctrl+Shift+\u{2193}")
    );
    assert_eq!(written("up"), both("\u{2191}", "\u{2191}"));
    assert_eq!(written("down"), both("\u{2193}", "\u{2193}"));
}

#[test]
fn the_page_keys_and_enter_have_their_names_in_the_language() {
    assert_eq!(
        written("shift-pageup"),
        both("Umschalt+Bild auf", "Shift+Page Up")
    );
    assert_eq!(
        written("shift-pagedown"),
        both("Umschalt+Bild ab", "Shift+Page Down")
    );
    assert_eq!(written("enter"), both("Eingabe", "Enter"));
    assert_eq!(written("ctrl-home"), both("Strg+Pos1", "Ctrl+Home"));
    assert_eq!(written("ctrl-end"), both("Strg+Ende", "Ctrl+End"));
    assert_eq!(written("delete"), both("Entf", "Delete"));
    assert_eq!(written("space"), both("Leertaste", "Space"));
}

#[test]
fn escape_and_signs_are_the_same_in_every_language() {
    assert_eq!(written("escape"), both("Esc", "Esc"));
    assert_eq!(written("ctrl-,"), both("Strg+,", "Ctrl+,"));
    assert_eq!(written(","), both(",", ","));
}

#[test]
fn a_minus_at_the_end_is_the_minus_key_only_after_a_separator() {
    assert_eq!(written("ctrl--"), both("Strg+-", "Ctrl+-"));
    assert_eq!(written("-"), both("-", "-"));
    // A separator with nothing behind it: the modifiers are all there is.
    assert_eq!(written("ctrl-"), both("Strg", "Ctrl"));
    assert_eq!(written("ctrl-shift-"), both("Strg+Umschalt", "Ctrl+Shift"));
}

#[test]
fn keys_that_are_empty_or_not_known_do_no_harm() {
    assert_eq!(written(""), both("", ""));
    // A separator with nothing before it.
    assert_eq!(written("-d"), both("D", "D"));
    // A name the list of keys does not hold stays as it is written.
    assert_eq!(written("ctrl-menu"), both("Strg+menu", "Ctrl+menu"));
    // A sign beyond ASCII is not made larger.
    assert_eq!(written("ctrl-\u{df}"), both("Strg+\u{df}", "Ctrl+\u{df}"));
}

#[test]
fn every_shortcut_of_the_list_can_be_written_in_both_languages() {
    for shortcut in all() {
        for locale in ["de", "en"] {
            let keys = display_in(shortcut.keys, locale);

            assert!(!keys.is_empty(), "{locale}: {}", shortcut.keys);
            // A name without a text would show as its translation key.
            assert!(
                !keys.contains("key."),
                "{locale}: {} is written {keys}",
                shortcut.keys
            );
            assert!(
                !keys.contains('-'),
                "{locale}: {} is written {keys}",
                shortcut.keys
            );
        }
    }
}

// The only test in this file that reads and sets the language of the
// program. The others name their language, so they can run beside it.
#[test]
fn keys_are_written_in_the_language_of_the_interface() {
    rust_i18n::set_locale("en");
    assert_eq!(display("ctrl-shift-d"), "Ctrl+Shift+D");
    assert_eq!(display("shift-pageup"), "Shift+Page Up");

    rust_i18n::set_locale("de");
    assert_eq!(display("ctrl-shift-d"), "Strg+Umschalt+D");
    assert_eq!(display("shift-pageup"), "Umschalt+Bild auf");
    assert_eq!(display("escape"), "Esc");

    rust_i18n::set_locale("en");
}
