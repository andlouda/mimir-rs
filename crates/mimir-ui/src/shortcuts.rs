//! The keyboard shortcuts a user should know, in one list.
//!
//! The list is there to be read: the settings page shows it. It binds no
//! keys. Every module binds its own in its `init`, and the list has to say
//! what those bindings do, in the same words for the same keys.
//!
//! Keys are held the way GPUI writes them (`ctrl-shift-d`). [`display`]
//! writes them the way a user reads them on a keyboard (`Strg+Umschalt+D`).

use rust_i18n::t;

/// Where a shortcut works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Wherever the keyboard is in the window.
    Window,
    /// While a pane has the keyboard.
    Pane,
    /// While the sidebar has the keyboard.
    Sidebar,
    /// While the agent panel has the keyboard.
    AgentPanel,
}

impl Scope {
    /// Every scope, in the order the page lists them.
    pub const ALL: [Scope; 4] = [
        Scope::Window,
        Scope::Pane,
        Scope::Sidebar,
        Scope::AgentPanel,
    ];
}

/// One keyboard shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    /// The keys as GPUI writes them, e.g. "ctrl-shift-d".
    pub keys: &'static str,
    /// The translation key of what it does, e.g. "keys.split_right".
    pub label: &'static str,
    pub scope: Scope,
}

const fn shortcut(keys: &'static str, label: &'static str, scope: Scope) -> Shortcut {
    Shortcut { keys, label, scope }
}

const ALL: &[Shortcut] = &[
    shortcut("ctrl-shift-d", "keys.split_right", Scope::Window),
    shortcut("ctrl-shift-e", "keys.split_down", Scope::Window),
    shortcut("ctrl-shift-w", "keys.close_pane", Scope::Window),
    shortcut("ctrl-shift-m", "keys.minimize_pane", Scope::Window),
    shortcut("ctrl-shift-o", "keys.restore_pane", Scope::Window),
    shortcut("ctrl-shift-z", "keys.zoom_pane", Scope::Window),
    shortcut("ctrl-shift-r", "keys.rename_pane", Scope::Window),
    shortcut("ctrl-shift-left", "keys.focus_left", Scope::Window),
    shortcut("ctrl-shift-right", "keys.focus_right", Scope::Window),
    shortcut("ctrl-shift-up", "keys.focus_up", Scope::Window),
    shortcut("ctrl-shift-down", "keys.focus_down", Scope::Window),
    shortcut("ctrl-shift-1", "keys.pane_by_digit", Scope::Window),
    shortcut("alt-1", "keys.pane_by_digit", Scope::Window),
    shortcut(
        crate::agent_tabs::NEXT_KEYS,
        "keys.next_agent",
        Scope::Window,
    ),
    shortcut(
        crate::agent_tabs::PREVIOUS_KEYS,
        "keys.previous_agent",
        Scope::Window,
    ),
    shortcut("ctrl-shift-b", "keys.toggle_sidebar", Scope::Window),
    shortcut("ctrl-shift-p", "keys.toggle_agent_panel", Scope::Window),
    shortcut("ctrl-shift-i", "keys.toggle_isolation", Scope::Window),
    shortcut("ctrl-shift-x", "keys.toggle_simple_commands", Scope::Window),
    shortcut("ctrl-shift-t", "keys.toggle_auto_mode", Scope::Window),
    shortcut("ctrl-shift-alt-t", "keys.end_all_auto_mode", Scope::Window),
    shortcut("ctrl-shift-alt-y", "keys.toggle_talking", Scope::Window),
    shortcut("ctrl-shift-h", "keys.show_record", Scope::Window),
    shortcut("ctrl-shift-y", "keys.ai_allow", Scope::Window),
    shortcut("ctrl-shift-n", "keys.ai_refuse", Scope::Window),
    shortcut(
        crate::closing::CLOSE_KEYS,
        "keys.close_message",
        Scope::Window,
    ),
    shortcut("ctrl-shift-s", "keys.open_ssh", Scope::Window),
    shortcut("ctrl-shift-k", "keys.open_vault", Scope::Window),
    shortcut("ctrl-shift-l", "keys.open_audit", Scope::Window),
    shortcut("ctrl-shift-g", "keys.open_sessions", Scope::Window),
    shortcut("ctrl-,", "keys.open_settings", Scope::Window),
    shortcut("escape", "keys.escape", Scope::Window),
    shortcut("ctrl-shift-c", "keys.copy", Scope::Pane),
    shortcut("ctrl-shift-v", "keys.paste", Scope::Pane),
    shortcut("ctrl-shift-f", "keys.search", Scope::Pane),
    shortcut("ctrl-shift-f10", "keys.pane_menu", Scope::Pane),
    shortcut("shift-pageup", "keys.scroll_page_up", Scope::Pane),
    shortcut("shift-pagedown", "keys.scroll_page_down", Scope::Pane),
    shortcut("up", "keys.sidebar_up", Scope::Sidebar),
    shortcut("down", "keys.sidebar_down", Scope::Sidebar),
    shortcut("enter", "keys.sidebar_choose", Scope::Sidebar),
    shortcut("left", "keys.sidebar_fold", Scope::Sidebar),
    shortcut("right", "keys.sidebar_unfold", Scope::Sidebar),
    shortcut("delete", "keys.sidebar_end", Scope::Sidebar),
    shortcut("escape", "keys.sidebar_keep", Scope::Sidebar),
    shortcut("alt-up", "keys.sidebar_folder_up", Scope::Sidebar),
    shortcut("alt-down", "keys.sidebar_folder_down", Scope::Sidebar),
    shortcut("tab", "keys.agent_panel_next", Scope::AgentPanel),
    shortcut("shift-tab", "keys.agent_panel_previous", Scope::AgentPanel),
    shortcut("enter", "keys.agent_panel_choose", Scope::AgentPanel),
    shortcut("end", "keys.agent_panel_newest", Scope::AgentPanel),
    shortcut("pageup", "keys.agent_panel_page_up", Scope::AgentPanel),
    shortcut("pagedown", "keys.agent_panel_page_down", Scope::AgentPanel),
    shortcut("ctrl-shift-c", "keys.copy", Scope::AgentPanel),
    shortcut(
        "ctrl-shift-a",
        "keys.agent_panel_copy_answer",
        Scope::AgentPanel,
    ),
    // The key that leads to the pane on the left elsewhere. From the panel
    // it leads back to the pane the keyboard came from.
    shortcut(
        "ctrl-shift-left",
        "keys.agent_panel_back",
        Scope::AgentPanel,
    ),
    shortcut("escape", "keys.agent_panel_close", Scope::AgentPanel),
];

/// Every shortcut, in the order the page lists them: what works in the
/// whole window, then in a pane, then in the sidebar, then in the agent
/// panel.
pub fn all() -> &'static [Shortcut] {
    ALL
}

/// The keys as a user reads them in the language of the interface:
/// "ctrl-shift-d" is "Strg+Umschalt+D" in German and "Ctrl+Shift+D" in
/// English.
///
/// Modifiers and named keys are translated, a single letter is written in
/// upper case, the arrow keys are arrows, and the parts are joined with `+`.
/// A part that is not known stays as it is written. Parts that are empty
/// are left out: "ctrl-" is "Ctrl", and nothing at all is the empty text.
/// Only a `-` at the very end that follows another `-`, or stands alone, is
/// the minus key: "ctrl--" is "Ctrl+-".
pub fn display(keys: &str) -> String {
    written(keys, |key| t!(key).into_owned())
}

/// [`display`] in a given language, whatever the language of the interface
/// is. For tests and tools.
pub fn display_in(keys: &str, locale: &str) -> String {
    written(keys, |key| t!(key, locale = locale).into_owned())
}

/// Writes keys for the user. `text` looks up the text of a translation key.
fn written(keys: &str, text: impl Fn(&str) -> String) -> String {
    let (modifiers, key) = split(keys);
    modifiers
        .split('-')
        .chain(std::iter::once(key))
        .filter(|part| !part.is_empty())
        .map(|part| name(part, &text))
        .collect::<Vec<_>>()
        .join("+")
}

/// The modifiers and the key of a key string. Either may be empty.
fn split(keys: &str) -> (&str, &str) {
    match keys.strip_suffix('-') {
        // "ctrl--" and "-": the last sign is the minus key, not a separator.
        Some(rest) if rest.is_empty() || rest.ends_with('-') => {
            (rest.strip_suffix('-').unwrap_or(rest), "-")
        }
        // "ctrl-": a separator with nothing behind it.
        Some(rest) => (rest, ""),
        None => keys.rsplit_once('-').unwrap_or(("", keys)),
    }
}

/// How one part of a key string is written for the user.
fn name(part: &str, text: &impl Fn(&str) -> String) -> String {
    let lower = part.to_ascii_lowercase();
    let key = match lower.as_str() {
        "ctrl" => "key.ctrl",
        "shift" => "key.shift",
        "alt" => "key.alt",
        // GPUI knows the key with the logo under three names.
        "super" | "cmd" | "win" => "key.super",
        "enter" => "key.enter",
        "tab" => "key.tab",
        "space" => "key.space",
        "backspace" => "key.backspace",
        "delete" => "key.delete",
        "insert" => "key.insert",
        "home" => "key.home",
        "end" => "key.end",
        "pageup" => "key.pageup",
        "pagedown" => "key.pagedown",
        // What follows is the same in every language.
        "escape" => return "Esc".to_owned(),
        "left" => return "\u{2190}".to_owned(),
        "up" => return "\u{2191}".to_owned(),
        "right" => return "\u{2192}".to_owned(),
        "down" => return "\u{2193}".to_owned(),
        // A letter, a digit or a sign, as it is printed on the key, and the
        // function keys.
        _ if lower.chars().count() == 1 || is_function_key(&lower) => {
            return part.to_ascii_uppercase();
        }
        _ => return part.to_owned(),
    };
    text(key)
}

/// Whether a key name in lower case is one of F1, F2 and so on.
fn is_function_key(key: &str) -> bool {
    let Some(number) = key.strip_prefix('f') else {
        return false;
    };
    !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
}
