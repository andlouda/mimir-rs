//! Every function a user can trigger in the window has a tool of the
//! control interface, or stands with a reason on the list of exceptions
//! (`docs/SPEC.md`, "Eingebaute KI und Steuerschnittstelle": "Ein Test hält
//! fest, dass kein Tastenkürzel und kein Knopf ohne Werkzeug bleibt").
//!
//! The triggers are taken from the code, not copied by hand: the key
//! bindings the window registers, every action GPUI knows, and the list of
//! shortcuts the settings page shows. Clicks and menu entries come in
//! through `mimir_ui::triggers`, whose matches over the buttons and events
//! of the window are exhaustive and checked against the list when the crate
//! is built.

use std::collections::{BTreeMap, BTreeSet};

use gpui::TestAppContext;
use mimir_proto::control::Tool;
use mimir_proto::PaneId;
use mimir_ui::agent_panel::AgentPanelEvent;
use mimir_ui::ai_page::AiPageEvent;
use mimir_ui::audit_page::AuditPageEvent;
use mimir_ui::hooks_page::HooksPageEvent;
use mimir_ui::inbox::InboxEvent;
use mimir_ui::markdown::MarkdownEvent;
use mimir_ui::overview_page::{OverviewPageEvent, OverviewView};
use mimir_ui::settings_page::SettingsPageEvent;
use mimir_ui::shortcuts;
use mimir_ui::sidebar::{Choice, SidebarEvent};
use mimir_ui::ssh_page::SshPageEvent;
use mimir_ui::terminal::{CloseChoice, TerminalViewEvent};
use mimir_ui::triggers::{self, Parity, Reason};
use mimir_ui::vault_page::VaultPageEvent;
use mimir_ui::workspace::{self, HeaderButton};

/// The names of the actions the key bindings of the window lead to, with
/// the keys of each, after the window registered its bindings as it does
/// at start.
fn bound_actions(cx: &mut TestAppContext) -> BTreeMap<String, Vec<String>> {
    cx.update(|cx| {
        workspace::init(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let mut bound: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for binding in keymap.bindings() {
            let name = gpui::Action::name(binding.action()).to_owned();
            let keys = binding
                .keystrokes()
                .iter()
                .map(|keystroke| keystroke.key().to_owned())
                .collect::<Vec<_>>()
                .join(" ");
            bound.entry(name).or_default().push(keys);
        }
        bound
    })
}

/// Every action GPUI has registered in this program, but those of GPUI
/// itself that the list names as foreign.
fn registered_actions(cx: &mut TestAppContext) -> BTreeSet<String> {
    cx.update(|cx| {
        cx.all_action_names()
            .iter()
            .filter(|name| {
                let namespace = name.split("::").next().unwrap_or_default();
                !triggers::FOREIGN_NAMESPACES
                    .iter()
                    .any(|(foreign, _)| *foreign == namespace)
            })
            .map(|name| name.to_string())
            .collect()
    })
}

fn listed_ids() -> BTreeSet<&'static str> {
    triggers::all().iter().map(|trigger| trigger.id).collect()
}

/// The tools an entry names, whether it is covered fully or partly.
fn tools_of(parity: &Parity) -> &'static [&'static str] {
    match *parity {
        Parity::Tools(tools) | Parity::Partly { tools, .. } => tools,
        Parity::Exception(_) | Parity::Missing(_) => &[],
    }
}

/// The parity of the entry with this id; the id must be on the list.
fn parity(id: &str) -> &'static Parity {
    &triggers::by_id(id)
        .unwrap_or_else(|| panic!("{id} is not on the list of triggers"))
        .parity
}

fn names(id: &str) -> &'static [&'static str] {
    tools_of(parity(id))
}

#[gpui::test]
fn every_key_binding_of_the_window_is_on_the_list(cx: &mut TestAppContext) {
    let bound = bound_actions(cx);
    let listed = listed_ids();
    assert!(
        bound.len() > 100,
        "the window binds far more than {} actions; were the bindings read?",
        bound.len()
    );
    let unlisted: Vec<String> = bound
        .iter()
        .filter(|(name, _)| !listed.contains(name.as_str()))
        .map(|(name, keys)| format!("{name} (keys {keys:?})"))
        .collect();
    assert!(
        unlisted.is_empty(),
        "bound to keys but neither given a tool nor an exception in \
         crates/mimir-ui/src/triggers.rs: {unlisted:#?}"
    );
}

#[gpui::test]
fn every_action_of_the_window_is_on_the_list(cx: &mut TestAppContext) {
    // An action can be reached without a key: from a menu entry or by
    // dispatch. It is a function all the same.
    let registered = registered_actions(cx);
    let listed = listed_ids();
    let unlisted: Vec<&String> = registered
        .iter()
        .filter(|name| !listed.contains(name.as_str()))
        .collect();
    assert!(
        unlisted.is_empty(),
        "an action of the window is neither given a tool nor an exception in \
         crates/mimir-ui/src/triggers.rs: {unlisted:#?}"
    );
}

#[gpui::test]
fn every_action_the_list_names_is_one_of_the_window(cx: &mut TestAppContext) {
    // An entry for an action that is gone would make the list say more than
    // the window does.
    let registered = registered_actions(cx);
    let bound = bound_actions(cx);
    let stale: Vec<&str> = triggers::all()
        .iter()
        .map(|trigger| trigger.id)
        .filter(|id| id.contains("::"))
        .filter(|id| !registered.contains(*id) && !bound.contains_key(*id))
        .collect();
    assert!(stale.is_empty(), "no such action: {stale:?}");
}

#[test]
fn every_shortcut_on_the_settings_page_is_on_the_list() {
    let named: BTreeSet<&str> = triggers::all()
        .iter()
        .flat_map(|trigger| trigger.shortcuts.iter().copied())
        .collect();
    let unlisted: Vec<String> = shortcuts::all()
        .iter()
        .filter(|shortcut| !named.contains(shortcut.label))
        .map(|shortcut| format!("{} ({})", shortcut.label, shortcut.keys))
        .collect();
    assert!(
        unlisted.is_empty(),
        "the settings page lists shortcuts that no entry of the list names: {unlisted:#?}"
    );
}

#[test]
fn every_shortcut_the_list_names_is_on_the_settings_page() {
    let shown: BTreeSet<&str> = shortcuts::all()
        .iter()
        .map(|shortcut| shortcut.label)
        .collect();
    for trigger in triggers::all() {
        for label in trigger.shortcuts {
            assert!(
                shown.contains(label),
                "{} names the shortcut {label}, which the settings page does not list",
                trigger.id
            );
        }
    }
}

#[test]
fn every_entry_is_on_the_list_once() {
    let mut seen = BTreeSet::new();
    for trigger in triggers::all() {
        assert!(seen.insert(trigger.id), "{} stands twice", trigger.id);
        assert!(!trigger.id.trim().is_empty(), "an entry without an id");
    }
}

#[test]
fn every_tool_the_list_names_exists() {
    let tools: BTreeSet<&str> = Tool::NAMES.into_iter().collect();
    for trigger in triggers::all() {
        let named = tools_of(&trigger.parity);
        if let Parity::Tools(_) = trigger.parity {
            assert!(!named.is_empty(), "{} names no tool", trigger.id);
        }
        for tool in named {
            assert!(
                tools.contains(tool),
                "{} names {tool}, which is no tool of the control interface",
                trigger.id
            );
        }
    }
    for only in triggers::client_only() {
        assert!(
            tools.contains(only.tool),
            "{} is listed as a tool for clients only, but there is no such tool",
            only.tool
        );
    }
}

#[test]
fn every_tool_is_named_by_an_entry_or_is_for_clients_only() {
    let named: BTreeSet<&str> = triggers::all()
        .iter()
        .flat_map(|trigger| tools_of(&trigger.parity).iter().copied())
        .collect();
    let client_only: BTreeSet<&str> = triggers::client_only()
        .iter()
        .map(|only| only.tool)
        .collect();
    for tool in Tool::NAMES {
        assert!(
            named.contains(tool) || client_only.contains(tool),
            "{tool} does what no trigger of the window does, and is not listed as \
             a tool for clients only"
        );
        assert!(
            !(named.contains(tool) && client_only.contains(tool)),
            "{tool} is named by a trigger and listed for clients only: one of them is wrong"
        );
    }
}

#[test]
fn every_exception_has_a_reason_and_names_its_source() {
    for trigger in triggers::all() {
        match &trigger.parity {
            Parity::Exception(reason) => {
                assert!(
                    !reason.text().trim().is_empty(),
                    "{}: an exception without a reason",
                    trigger.id
                );
                let source = reason.source();
                assert!(
                    source.contains("docs/SPEC.md") || source.contains("docs/BLOCKED.md"),
                    "{}: the reason {reason:?} names no decision in SPEC or BLOCKED: {source}",
                    trigger.id
                );
            }
            Parity::Missing(wanted) | Parity::Partly {
                missing: wanted, ..
            } => assert!(
                !wanted.trim().is_empty(),
                "{}: a gap that does not say what is missing",
                trigger.id
            ),
            Parity::Tools(_) => {}
        }
    }
    for only in triggers::client_only() {
        assert!(
            !only.reason.trim().is_empty(),
            "{}: listed for clients only without a reason",
            only.tool
        );
    }
}

#[test]
fn every_reason_is_used_and_says_where_it_was_decided() {
    for reason in Reason::ALL {
        assert!(!reason.text().trim().is_empty(), "{reason:?} says nothing");
        assert!(
            reason.source().contains("docs/"),
            "{reason:?} names no document"
        );
        assert!(
            triggers::all()
                .iter()
                .any(|trigger| matches!(trigger.parity, Parity::Exception(used) if used == reason)),
            "{reason:?} is the reason of no entry"
        );
    }
}

/// The gaps: functions of the window with no tool and no reason against
/// one. They are known and counted here; a new one fails until it is
/// written down here, and a closed one fails until it is taken out.
const KNOWN_GAPS: &[&str] = &[
    "workspace::ToggleSidebar",
    "workspace::OpenSettings",
    "workspace::OpenSsh",
    "workspace::OpenAudit",
    "sidebar::Fold",
    "sidebar::Unfold",
    "sidebar::AskToEnd",
    "event:SidebarEvent.SettingsRequested",
    "event:SidebarEvent.SshRequested",
    "event:SidebarEvent.AuditRequested",
    "event:SidebarEvent.SessionOpenRequested",
    "event:SidebarEvent.SessionEndRequested",
    "event:AiPageEvent.LogRequested",
    "pointer:drag-divider",
    "pointer:drag-pane-header",
];

#[test]
fn the_gaps_are_known_and_counted() {
    let gaps: BTreeSet<&str> = triggers::all()
        .iter()
        .filter(|trigger| {
            matches!(
                trigger.parity,
                Parity::Missing(_) | Parity::Partly { .. }
            )
        })
        .map(|trigger| trigger.id)
        .collect();
    let known: BTreeSet<&str> = KNOWN_GAPS.iter().copied().collect();
    let new: Vec<&&str> = gaps.difference(&known).collect();
    let closed: Vec<&&str> = known.difference(&gaps).collect();
    assert!(
        new.is_empty(),
        "new gaps: build their tools, or write them down in KNOWN_GAPS and \
         docs/BLOCKED.md: {new:?}"
    );
    assert!(
        closed.is_empty(),
        "these gaps are closed or gone: take them out of KNOWN_GAPS: {closed:?}"
    );
}

#[test]
fn the_buttons_in_the_header_of_a_pane_do_what_the_tools_do() {
    let cases = [
        (HeaderButton::AgentPanel, "show_agent_panel"),
        (HeaderButton::SplitRight, "open_pane"),
        (HeaderButton::SplitDown, "open_pane"),
        (HeaderButton::Zoom, "zoom_pane"),
        (HeaderButton::Minimize, "minimize_pane"),
        (HeaderButton::Close, "close_pane"),
    ];
    for (button, tool) in cases {
        let id = triggers::header_button(button);
        assert!(names(id).contains(&tool), "{button:?} ({id}) should name {tool}");
    }
}

#[test]
fn the_answers_before_closing_a_pane_do_what_the_tools_do() {
    assert!(names(triggers::close_choice(CloseChoice::Close)).contains(&"close_pane"));
    assert!(names(triggers::close_choice(CloseChoice::Detach)).contains(&"detach_pane"));
    assert!(matches!(
        parity(triggers::close_choice(CloseChoice::Cancel)),
        Parity::Exception(Reason::OwnQuestion)
    ));
}

#[test]
fn the_choices_of_the_sidebar_do_what_the_folder_tools_do() {
    let into = Choice::Into {
        folder: "f".into(),
        name: "n".into(),
    };
    let cases = [
        (Choice::IntoNewFolder, "create_folder"),
        (into, "move_to_folder"),
        (Choice::OutOfFolder, "move_to_folder"),
        (Choice::Rename, "rename_folder"),
        (Choice::Up, "move_folder"),
        (Choice::Down, "move_folder"),
        (Choice::Remove, "remove_folder"),
        (Choice::ConfirmRemove, "remove_folder"),
    ];
    for (choice, tool) in cases {
        let id = triggers::sidebar_choice(&choice);
        assert!(names(id).contains(&tool), "{choice:?} ({id}) should name {tool}");
    }
}

#[test]
fn what_the_sidebar_asks_for_is_on_the_list() {
    let pane = PaneId(1);
    let cases = [
        (SidebarEvent::PaneChosen(pane), Some("focus_pane")),
        (SidebarEvent::InboxRequested, Some("show_inbox")),
        (SidebarEvent::OverviewRequested, Some("show_terminal_overview")),
        (
            SidebarEvent::ConnectRequested {
                profile: "p".into(),
            },
            Some("connect_profile"),
        ),
        (
            SidebarEvent::FolderRemoveRequested { folder: "f".into() },
            Some("remove_folder"),
        ),
        (
            SidebarEvent::PaneFolderRequested { pane, folder: None },
            Some("move_to_folder"),
        ),
        (SidebarEvent::VaultRequested, None),
        (SidebarEvent::HooksRequested, None),
        (SidebarEvent::AiRequested, None),
    ];
    for (event, tool) in cases {
        let id = triggers::sidebar_event(&event);
        match tool {
            Some(tool) => assert!(names(id).contains(&tool), "{event:?} ({id}) should name {tool}"),
            None => assert!(
                matches!(parity(id), Parity::Exception(_)),
                "{event:?} ({id}) should be an exception"
            ),
        }
    }
}

#[test]
fn the_pages_lead_to_their_tools_or_their_reasons() {
    assert!(names(triggers::ssh_page_event(&SshPageEvent::ConnectRequested {
        id: "p".into()
    }))
    .contains(&"connect_profile"));
    assert!(matches!(
        parity(triggers::ssh_page_event(&SshPageEvent::ImportRequested)),
        Parity::Exception(Reason::Profiles)
    ));
    assert!(matches!(
        parity(triggers::ssh_page_event(&SshPageEvent::KeysRequested)),
        Parity::Exception(Reason::SshFiles)
    ));
    assert!(names(triggers::settings_page_event(
        &SettingsPageEvent::TextSizeChosen(Default::default())
    ))
    .contains(&"set_text_size"));
    assert!(names(triggers::overview_page_event(
        &OverviewPageEvent::ViewChosen(OverviewView::Agents)
    ))
    .contains(&"show_agent_overview"));
    assert!(names(triggers::overview_page_event(&OverviewPageEvent::Chosen(PaneId(2))))
        .contains(&"focus_pane"));
    assert!(names(triggers::inbox_event(&InboxEvent::Chosen(PaneId(2)))).contains(&"focus_pane"));
    assert!(names(triggers::agent_panel_event(&AgentPanelEvent::Closed))
        .contains(&"hide_agent_panel"));
    assert!(
        names(triggers::agent_panel_event(&AgentPanelEvent::LinkChosen(
            "https://example.org".into()
        )))
        .contains(&"open_link")
    );
    assert!(names(triggers::markdown_event(&MarkdownEvent::LinkChosen(
        "https://example.org".into()
    )))
    .contains(&"open_link"));
    assert!(matches!(
        parity(triggers::audit_page_event(&AuditPageEvent::RefreshRequested)),
        Parity::Exception(Reason::AuditLog)
    ));
    assert!(matches!(
        parity(triggers::ai_page_event(&AiPageEvent::AccessToggled(true))),
        Parity::Exception(Reason::ClientRights)
    ));
}

#[test]
fn nothing_at_the_vault_reaches_a_tool() {
    // docs/BLOCKED.md, 20 December 2026: a client can neither read nor open
    // the vault.
    for event in [
        VaultPageEvent::Closed,
        VaultPageEvent::LockRequested,
        VaultPageEvent::KeyStatusRequested,
    ] {
        let id = triggers::vault_page_event(&event);
        assert!(
            matches!(parity(id), Parity::Exception(Reason::Vault)),
            "{event:?} ({id})"
        );
    }
    assert!(matches!(
        parity("workspace::OpenVault"),
        Parity::Exception(Reason::Vault)
    ));
}

#[test]
fn nothing_about_hooks_reaches_a_tool() {
    // docs/SPEC.md, "Keine Werkzeuge für Hooks". The link to the vendor's
    // documentation on the page is an address like any other.
    for event in [
        HooksPageEvent::HostsReadRequested,
        HooksPageEvent::HostReadRequested {
            profile: "p".into(),
        },
        HooksPageEvent::HostPlanDropped {
            profile: "p".into(),
        },
    ] {
        let id = triggers::hooks_page_event(&event);
        assert!(
            matches!(parity(id), Parity::Exception(Reason::Hooks)),
            "{event:?} ({id})"
        );
    }
    assert!(matches!(
        parity(triggers::ssh_page_event(&SshPageEvent::HooksSetUpRequested {
            id: "p".into()
        })),
        Parity::Exception(Reason::Hooks)
    ));
}

#[test]
fn only_the_user_isolates_a_pane_and_answers_a_client() {
    for id in [
        "workspace::ToggleIsolation",
        "workspace::AllowAi",
        "workspace::RefuseAi",
    ] {
        assert!(
            matches!(parity(id), Parity::Exception(_)),
            "{id} must never be given a tool"
        );
    }
}

#[test]
fn what_is_typed_into_a_pane_is_what_the_writing_tools_do() {
    let id = triggers::terminal_event(&TerminalViewEvent::Input(b"ls".to_vec()));
    for tool in ["write_text", "send_key", "send_enter", "run_command"] {
        assert!(names(id).contains(&tool), "typing should name {tool}");
    }
    let id = triggers::terminal_event(&TerminalViewEvent::LinkChosen("https://example.org".into()));
    assert!(names(id).contains(&"open_link"));
    assert!(names(triggers::terminal_event(&TerminalViewEvent::DetachRequested))
        .contains(&"detach_pane"));
}
