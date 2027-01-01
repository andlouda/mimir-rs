//! Every function of the window can be reached without a pointer (the owner,
//! 30 December 2026: "every action of the window reachable without the
//! mouse"), or stands here with the reason why not (`docs/SPEC.md`, "Ohne
//! Maus").
//!
//! The functions come from the code: every action GPUI knows and every entry
//! of `mimir_ui::triggers` that is a click, an entry of a menu or a gesture.
//! What a page asks of its owner (`event:`) is no way in of its own: the pages
//! are walked with Tab in their own tests.

use std::collections::{BTreeMap, BTreeSet};

use gpui::TestAppContext;
use mimir_ui::{triggers, workspace};

/// How the hand gets there without a pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// This action does the same, and has keys.
    Action(&'static str),
    /// Every entry of the menu of a pane, with the arrows and Enter.
    PaneMenu,
    /// A stop of the Tab key on its page or in its bar.
    Tab,
    /// Keys of its own while the question stands (read as they are, no
    /// action).
    Keys,
    /// The desktop has keys for it, for every window.
    Desktop,
    /// The pointer alone, on purpose: a yes that gives an AI something that
    /// lasts, or lifts a protection, is no key a program could send beside the
    /// first one (docs/SPEC.md, "Aufheben braucht eine Bestätigung").
    OnPurpose,
    /// The pointer alone, and nobody decided that it should be: a known gap
    /// in docs/BLOCKED.md.
    Gap,
}

use Way::{Action, Desktop, Gap, Keys, OnPurpose, PaneMenu, Tab};

const MENU: &str = "terminal::ShowMenu";

/// The actions that have no keys.
const ACTIONS: [(&str, Way); 2] = [
    ("terminal::CopyLastOutput", PaneMenu),
    ("terminal::CopyAsOneLine", PaneMenu),
];

/// The clicks and gestures.
const CLICKS: [(&str, Way); 61] = [
    ("pointer:click-pane", Action("workspace::FocusLeft")),
    ("click:agent-tab", Action("agent_tabs::NextAgent")),
    ("click:agent-tabs.more-waiting", Action("sidebar::Activate")),
    ("click:agent-tabs.more", Action("agent_tabs::NextAgent")),
    (
        "click:corner.hide-sidebar",
        Action("workspace::ToggleSidebar"),
    ),
    (
        "click:corner.show-sidebar",
        Action("workspace::ToggleSidebar"),
    ),
    // It stands there while the sidebar is away: the same lamp is a stop in
    // the sidebar, once Ctrl+Shift+B brought that back.
    ("click:corner.lamp", Action("sidebar::Activate")),
    ("click:window.minimise", Desktop),
    ("click:window.maximise", Desktop),
    ("click:window.restore", Desktop),
    ("click:window.leave-fullscreen", Desktop),
    ("click:window.close", Desktop),
    ("pointer:window.move", Desktop),
    ("pointer:window.resize", Desktop),
    ("pointer:window.menu", Desktop),
    ("pointer:window.zoom", Desktop),
    ("pointer:terminal-select-and-middle-paste", Gap),
    ("pointer:terminal-wheel", Action("terminal::ScrollPageUp")),
    ("pointer:terminal-mouse-reports", Keys),
    ("click:paste-question.answer", Keys),
    ("click:logged-in.dismiss", Action("message::CloseMessage")),
    ("click:agent-forward.read", Action("message::CloseMessage")),
    ("click:close-question.close", Keys),
    ("click:close-question.detach", Keys),
    ("click:close-question.cancel", Keys),
    ("click:header.access", Action("workspace::ToggleIsolation")),
    (
        "click:header.agent-panel",
        Action("workspace::ToggleAgentPanel"),
    ),
    ("click:header.split-right", Action("workspace::SplitRight")),
    ("click:header.split-down", Action("workspace::SplitDown")),
    ("click:header.zoom", Action("workspace::ZoomPane")),
    ("click:header.minimize", Action("workspace::MinimizePane")),
    ("click:header.close", Action("workspace::ClosePane")),
    ("pointer:drag-divider", Gap),
    ("pointer:drag-pane-header", Gap),
    // Once and no have keys; what lasts is the pointer's.
    ("click:question-bar.answer", OnPurpose),
    ("click:question-bar.hide", Action("message::CloseMessage")),
    (
        "click:question-bar.show",
        Action("workspace::ShowQuestions"),
    ),
    ("click:tmux-offer", Gap),
    ("click:lift-bar.answer", OnPurpose),
    ("click:hooks-offer", Gap),
    ("click:notice.dismiss", Action("message::CloseMessage")),
    (
        "click:sidebar-choice.into-new-folder",
        Action("sidebar::ShowChoices"),
    ),
    ("click:sidebar-choice.into", Action("sidebar::ShowChoices")),
    (
        "click:sidebar-choice.out-of-folder",
        Action("sidebar::ShowChoices"),
    ),
    (
        "click:sidebar-choice.rename",
        Action("sidebar::ShowChoices"),
    ),
    ("click:sidebar-choice.up", Action("sidebar::ShowChoices")),
    ("click:sidebar-choice.down", Action("sidebar::ShowChoices")),
    (
        "click:sidebar-choice.remove",
        Action("sidebar::ShowChoices"),
    ),
    (
        "click:sidebar-choice.confirm-remove",
        Action("sidebar::ShowChoices"),
    ),
    ("click:settings.preset", Tab),
    ("click:preset-bar.answer", OnPurpose),
    ("click:settings.built-from", Tab),
    ("click:ssh-page.profile-form", Tab),
    ("click:pane-unreached.known-hosts", Gap),
    ("click:connection-test-offer.test", Gap),
    (
        "click:connection-test-offer.close",
        Action("message::CloseMessage"),
    ),
    ("click:vault-page.controls", Tab),
    ("click:ai-page.controls", Tab),
    ("click:hooks-page.controls", Tab),
    ("click:record-page.controls", Tab),
    ("click:audit-page.filter", Tab),
];

/// The actions of the window that have keys, after it registered them.
fn bound(cx: &mut TestAppContext) -> BTreeSet<String> {
    cx.update(|cx| {
        workspace::init(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .map(|binding| gpui::Action::name(binding.action()).to_owned())
            .collect()
    })
}

/// The group a click of the page of the record stands in: its five controls
/// are stops of one page.
fn listed_as(id: &str) -> &str {
    if id.starts_with("click:record-page.") {
        "click:record-page.controls"
    } else {
        id
    }
}

/// The production change this fails for: an action of the window that gets no
/// key and nobody says how the hand reaches it; or one that lost its keys.
#[gpui::test]
fn every_action_has_keys_or_a_way_without_a_pointer(cx: &mut TestAppContext) {
    let bound = bound(cx);
    let known: BTreeSet<String> = cx.update(|cx| {
        let foreign = |name: &str| {
            let namespace = name.split("::").next().unwrap_or_default();
            triggers::FOREIGN_NAMESPACES
                .iter()
                .any(|(foreign, _)| *foreign == namespace)
        };
        cx.all_action_names()
            .iter()
            .filter(|name| !foreign(name))
            .map(|name| name.to_string())
            .collect()
    });
    let without: Vec<&String> = known.difference(&bound).collect();
    let named: Vec<&str> = ACTIONS.iter().map(|(name, _)| *name).collect();
    let missing: Vec<&&String> = without
        .iter()
        .filter(|name| !named.contains(&name.as_str()))
        .collect();
    assert!(missing.is_empty(), "no key and no way: {missing:?}");
    for name in named {
        assert!(
            without.iter().any(|one| *one == name),
            "{name} has keys now"
        );
    }
    assert!(bound.contains(MENU), "the menu of a pane has keys");
}

/// The same for what is clicked or done with the pointer.
#[gpui::test]
fn every_click_has_a_way_without_a_pointer_or_a_reason(cx: &mut TestAppContext) {
    let bound = bound(cx);
    let ways: BTreeMap<&str, Way> = CLICKS.into_iter().collect();
    assert_eq!(ways.len(), CLICKS.len(), "one line for each");
    let mut met = BTreeSet::new();
    for trigger in triggers::all() {
        let id = listed_as(trigger.id);
        if id.starts_with("menu:terminal.") {
            continue;
        }
        if !["click:", "menu:", "pointer:"]
            .iter()
            .any(|kind| id.starts_with(kind))
        {
            continue;
        }
        let Some(way) = ways.get(id) else {
            panic!("{id}: how does the hand get there without a pointer?");
        };
        if let Action(name) = way {
            assert!(bound.contains(*name), "{id}: {name} has no keys");
        }
        met.insert(id);
    }
    let gone: Vec<&&str> = ways.keys().filter(|id| !met.contains(**id)).collect();
    assert!(gone.is_empty(), "no such click any more: {gone:?}");
    // The known gaps, counted: a new one is written down in docs/BLOCKED.md.
    let gaps = ways.values().filter(|way| **way == Gap).count();
    assert_eq!(gaps, 7, "docs/BLOCKED.md, \"Ohne Maus\"");
}
