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
use mimir_ui::known_hosts_page::KnownHostsEvent;
use mimir_ui::markdown::MarkdownEvent;
use mimir_ui::overview_page::{OverviewPageEvent, OverviewView};
use mimir_ui::record_page::{RecordFor, RecordPageEvent};
use mimir_ui::sessions_page::SessionsPageEvent;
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
            Parity::Missing(wanted)
            | Parity::Partly {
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
/// written down here, and a closed one fails until it is taken out. The
/// fifteen of 21 December 2026 are closed by the tools for arranging the
/// window and for the sessions of this machine; none is left.
const KNOWN_GAPS: &[&str] = &[];

#[test]
fn the_gaps_are_known_and_counted() {
    let gaps: BTreeSet<&str> = triggers::all()
        .iter()
        .filter(|trigger| matches!(trigger.parity, Parity::Missing(_) | Parity::Partly { .. }))
        .map(|trigger| trigger.id)
        .collect();
    let known: BTreeSet<&str> = KNOWN_GAPS.iter().copied().collect();
    assert_eq!(
        known.len(),
        KNOWN_GAPS.len(),
        "a gap stands twice in KNOWN_GAPS: the count would say more than there is"
    );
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
fn no_function_of_the_window_is_left_without_a_tool_or_a_reason() {
    // 21 December 2026: the gaps are closed, and none may come back
    // unwritten.
    let gaps: Vec<&str> = triggers::all()
        .iter()
        .filter(|trigger| matches!(trigger.parity, Parity::Missing(_) | Parity::Partly { .. }))
        .map(|trigger| trigger.id)
        .collect();
    assert!(gaps.is_empty(), "gaps: {gaps:?}");
}

#[test]
fn arranging_the_window_has_its_tools() {
    let cases = [
        ("workspace::ToggleSidebar", "show_sidebar"),
        ("workspace::ToggleSidebar", "hide_sidebar"),
        ("workspace::OpenSettings", "show_page"),
        ("workspace::OpenSsh", "show_page"),
        ("workspace::OpenAudit", "show_page"),
        ("sidebar::Fold", "fold_group"),
        ("sidebar::Unfold", "fold_group"),
        ("pointer:drag-divider", "resize_split"),
        ("pointer:drag-divider", "set_width"),
        ("pointer:drag-pane-header", "move_pane"),
        // On a host by its profile, on this machine by `local`.
        ("sidebar::AskToEnd", "end_host_session"),
    ];
    for (id, tool) in cases {
        assert!(names(id).contains(&tool), "{id} should name {tool}");
    }
    let sidebar = [
        (SidebarEvent::SettingsRequested, "show_page"),
        (SidebarEvent::SshRequested, "show_page"),
        (SidebarEvent::AuditRequested, "show_page"),
        (
            SidebarEvent::SessionOpenRequested {
                profile: String::new(),
                session: "pane-2".into(),
            },
            "open_host_session",
        ),
        (
            SidebarEvent::SessionEndRequested {
                profile: String::new(),
                session: "pane-2".into(),
            },
            "end_host_session",
        ),
    ];
    for (event, tool) in sidebar {
        let id = triggers::sidebar_event(&event);
        assert!(
            names(id).contains(&tool),
            "{event:?} ({id}) should name {tool}"
        );
    }
    // The way to the log from the page AI shows the page, and nothing of
    // the log reaches a client: its own controls stay an exception.
    assert!(names(triggers::ai_page_event(&AiPageEvent::LogRequested)).contains(&"show_page"));
    assert!(matches!(
        parity(triggers::audit_page_event(
            &AuditPageEvent::RefreshRequested
        )),
        Parity::Exception(Reason::AuditLog)
    ));
}

#[test]
fn the_port_forwards_of_the_page_ssh_have_their_tools() {
    let forward = mimir_proto::PortForward {
        profile: "0123456789abcdef0123456789abcdef".into(),
        local_port: 3000,
        remote_host: "localhost".into(),
        remote_port: 3000,
    };
    assert!(
        names(triggers::ssh_page_event(&SshPageEvent::ForwardRequested(
            forward
        )))
        .contains(&"add_forward")
    );
    assert!(names(triggers::ssh_page_event(
        &SshPageEvent::EndForwardRequested {
            profile: "0123456789abcdef0123456789abcdef".into(),
            local_port: 3000,
        }
    ))
    .contains(&"remove_forward"));
    // Which forwards stand is read like what the window shows.
    assert!(triggers::client_only()
        .iter()
        .any(|only| only.tool == "list_forwards"));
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
        assert!(
            names(id).contains(&tool),
            "{button:?} ({id}) should name {tool}"
        );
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
        assert!(
            names(id).contains(&tool),
            "{choice:?} ({id}) should name {tool}"
        );
    }
}

#[test]
fn what_the_sidebar_asks_for_is_on_the_list() {
    let pane = PaneId(1);
    let cases = [
        (SidebarEvent::PaneChosen(pane), Some("focus_pane")),
        (SidebarEvent::InboxRequested, Some("show_inbox")),
        (
            SidebarEvent::OverviewRequested,
            Some("show_terminal_overview"),
        ),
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
            Some(tool) => assert!(
                names(id).contains(&tool),
                "{event:?} ({id}) should name {tool}"
            ),
            None => assert!(
                matches!(parity(id), Parity::Exception(_)),
                "{event:?} ({id}) should be an exception"
            ),
        }
    }
}

#[test]
fn the_pages_lead_to_their_tools_or_their_reasons() {
    assert!(
        names(triggers::ssh_page_event(&SshPageEvent::ConnectRequested {
            id: "p".into()
        }))
        .contains(&"connect_profile")
    );
    assert!(matches!(
        parity(triggers::ssh_page_event(&SshPageEvent::ImportRequested)),
        Parity::Exception(Reason::Profiles)
    ));
    assert!(matches!(
        parity(triggers::ssh_page_event(&SshPageEvent::KeysRequested)),
        Parity::Exception(Reason::SshFiles)
    ));
    // "Test connection" is what connect_profile does for a client, here and
    // in the offer after a profile was switched to a key of Mimir's.
    assert!(
        names(triggers::ssh_page_event(&SshPageEvent::TestRequested {
            id: "p".into()
        }))
        .contains(&"connect_profile")
    );
    assert!(names(triggers::connection_test_offer(true)).contains(&"connect_profile"));
    assert!(names(triggers::settings_page_event(
        &SettingsPageEvent::TextSizeChosen(Default::default())
    ))
    .contains(&"set_text_size"));
    assert!(names(triggers::overview_page_event(
        &OverviewPageEvent::ViewChosen(OverviewView::Agents)
    ))
    .contains(&"show_agent_overview"));
    assert!(
        names(triggers::overview_page_event(&OverviewPageEvent::Chosen(
            PaneId(2)
        )))
        .contains(&"focus_pane")
    );
    assert!(names(triggers::inbox_event(&InboxEvent::Chosen(PaneId(2)))).contains(&"focus_pane"));
    assert!(
        names(triggers::agent_panel_event(&AgentPanelEvent::Closed)).contains(&"hide_agent_panel")
    );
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
        parity(triggers::audit_page_event(
            &AuditPageEvent::RefreshRequested
        )),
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
    // Forgetting the secret kept at a profile is the vault as well
    // (docs/SPEC.md, "Ausnahmen von der Werkzeugregel").
    for slot in mimir_proto::SecretSlot::all() {
        assert!(matches!(
            parity(triggers::ssh_page_event(
                &SshPageEvent::ForgetSecretRequested {
                    id: "p".into(),
                    slot
                }
            )),
            Parity::Exception(Reason::Vault)
        ));
    }
    // No client takes the protection of the memory away, and none makes
    // the seals anew: that would take the alarm away (docs/SPEC.md, "Tresor
    // ohne Schutz des Speichers", "Siegel neu anlegen").
    assert!(matches!(
        parity(triggers::vault_page_event(
            &VaultPageEvent::OpenUnprotectedRequested
        )),
        Parity::Exception(Reason::Vault)
    ));
    assert!(matches!(
        parity(triggers::vault_page_event(
            &VaultPageEvent::SealsAnewRequested {
                proof: mimir_proto::VaultProof::Master {
                    master: mimir_proto::SecretText::new(String::new()),
                },
            }
        )),
        Parity::Exception(Reason::ClientRights)
    ));
    assert!(matches!(
        parity(triggers::vault_page_event(
            &VaultPageEvent::RecordKeyAnewRequested {
                proof: mimir_proto::VaultProof::Master {
                    master: mimir_proto::SecretText::new(String::new()),
                },
            }
        )),
        Parity::Exception(Reason::Vault)
    ));
    assert!(matches!(
        parity(triggers::ai_page_event(&AiPageEvent::SealsAnewRequested)),
        Parity::Exception(Reason::ClientRights)
    ));
}

#[test]
fn a_client_reads_the_record_of_a_pane_and_does_nothing_else_with_it() {
    // docs/SPEC.md, "Aufzeichnung der Agenten": read_record for a pane the
    // client may see; no tool switches the record or its level, deletes it
    // or reads it for a whole host.
    let id = triggers::agent_panel_event(&AgentPanelEvent::RecordRequested);
    assert!(
        names(id).contains(&"read_record"),
        "{id} should name read_record"
    );
    let id = triggers::record_page_event(&RecordPageEvent::RefreshRequested);
    assert!(
        names(id).contains(&"read_record"),
        "{id} should name read_record"
    );
    assert!(matches!(
        parity(triggers::record_page_event(&RecordPageEvent::Closed)),
        Parity::Exception(Reason::PageStaysWithUser)
    ));
    let pane = RecordFor::Pane {
        pane: PaneId(1),
        name: "Shell".into(),
        digit: Some(1),
    };
    let host = RecordFor::Host {
        profile: Some("p".into()),
        label: "p".into(),
    };
    let record_only = [
        triggers::record_page_event(&RecordPageEvent::DeleteRequested(pane)),
        triggers::record_page_event(&RecordPageEvent::DeleteRequested(host)),
        triggers::hooks_page_event(&HooksPageEvent::RecordLevelChosen {
            profile: None,
            level: mimir_proto::RecordLevel::Prompts,
        }),
        triggers::hooks_page_event(&HooksPageEvent::RecordLevelChosen {
            profile: Some("p".into()),
            level: mimir_proto::RecordLevel::Off,
        }),
        triggers::hooks_page_event(&HooksPageEvent::RecordRequested { profile: None }),
        triggers::hooks_page_event(&HooksPageEvent::RecordRequested {
            profile: Some("p".into()),
        }),
        "click:record-page.delete",
        triggers::record_page_event(&RecordPageEvent::SealPlainRequested),
        triggers::record_page_event(&RecordPageEvent::RemovePlainRequested),
        "click:record-page.plain",
    ];
    for id in record_only {
        assert!(
            matches!(parity(id), Parity::Exception(Reason::Record)),
            "{id} must never be given a tool"
        );
    }
}

#[test]
fn no_client_touches_the_known_hosts_or_a_changed_host_key() {
    // docs/SPEC.md, "Seite 'Bekannte Hosts' und ein geänderter
    // Host-Schlüssel" (owner's decision D12).
    let print = mimir_proto::ssh::HostKeyFingerprint::parse(
        "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s",
    )
    .expect("its form");
    let host_keys = [
        triggers::ssh_page_event(&SshPageEvent::KnownHostsRequested),
        triggers::unreached_known_hosts(),
        triggers::known_hosts_event(&KnownHostsEvent::RefreshRequested),
        triggers::known_hosts_event(&KnownHostsEvent::RemoveRequested {
            pane: PaneId(1),
            line: 1,
            old: print.clone(),
            sent: print,
            typed: String::new(),
        }),
        triggers::known_hosts_event(&KnownHostsEvent::ConfirmRequested(String::new())),
    ];
    for id in host_keys {
        assert!(
            matches!(parity(id), Parity::Exception(Reason::HostKeys)),
            "{id} must never be given a tool"
        );
    }
    // Connecting again is what connect_profile does, asked every time.
    assert!(names(triggers::known_hosts_event(
        &KnownHostsEvent::ConnectRequested(PaneId(1))
    ))
    .contains(&"connect_profile"));
    for name in Tool::NAMES {
        assert!(
            !name.contains("host_key") && !name.contains("known"),
            "{name}"
        );
    }
}

#[test]
fn the_switches_at_a_pane_on_the_page_ai_are_the_users_alone() {
    // docs/SPEC.md, "Was die KI in jedem Pane darf" (owner's decision D7):
    // a client reads its part with list_pane_rights and switches nothing.
    assert!(matches!(
        parity(triggers::ai_page_event(&AiPageEvent::PaneIsolationToggled(
            1
        ))),
        Parity::Exception(Reason::Isolation)
    ));
    for event in [
        AiPageEvent::PaneSimpleToggled(1),
        // A client may end it in one pane (`end_auto_mode`), never everywhere
        // and never switch it on.
        AiPageEvent::AutoModeAllOff,
        AiPageEvent::OpenToggled,
        AiPageEvent::PanePermissionsTaken(1),
        AiPageEvent::PaneLevelChosen(1, mimir_proto::control::Level::Read),
        AiPageEvent::PaneSetToggled {
            pane: 1,
            set: "review_read_only".to_owned(),
            on: true,
        },
        AiPageEvent::SetAdded("MR review".to_owned()),
        AiPageEvent::SetRemoved("0123456789abcdef0123456789abcdef".to_owned()),
        // The clients the user made (docs/SPEC.md, "Schlüssel je KI-Client").
        AiPageEvent::ClientAdded("laptop".to_owned(), mimir_proto::control::Level::Read),
        AiPageEvent::ClientLevelChosen(
            "0123456789abcdef0123456789abcdef".to_owned(),
            mimir_proto::control::Level::Read,
        ),
        AiPageEvent::ClientPinned(
            "0123456789abcdef0123456789abcdef".to_owned(),
            "/usr/bin/node".to_owned(),
        ),
        AiPageEvent::ClientUnpinned("0123456789abcdef0123456789abcdef".to_owned()),
        AiPageEvent::ClientsChecked,
        AiPageEvent::ClientRemoved("0123456789abcdef0123456789abcdef".to_owned()),
    ] {
        assert!(matches!(
            parity(triggers::ai_page_event(&event)),
            Parity::Exception(Reason::ClientRights)
        ));
    }
    assert!(triggers::client_only()
        .iter()
        .any(|only| only.tool == "list_pane_rights"));
    assert!(triggers::client_only()
        .iter()
        .any(|only| only.tool == "end_auto_mode"));
}

/// The ids in the list of "Ausnahmen von der Werkzeugregel" in
/// docs/SPEC.md: one `Reason::…` in each point, in the order there.
fn exceptions_in_the_spec() -> Vec<String> {
    const HEAD: &str = "**Ausnahmen von der Werkzeugregel**";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/SPEC.md");
    let spec = std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let mut lines = spec.lines().skip_while(|line| !line.starts_with(HEAD));
    assert!(
        lines.next().is_some(),
        "docs/SPEC.md has no paragraph {HEAD}"
    );
    // The list follows the paragraph after an empty line; it ends at the
    // first line that is no point of it.
    let points: Vec<&str> = lines
        .skip_while(|line| line.trim().is_empty())
        .take_while(|line| line.starts_with("- "))
        .collect();
    assert!(
        !points.is_empty(),
        "the paragraph {HEAD} in docs/SPEC.md is not followed by its list"
    );
    points
        .iter()
        .map(|point| {
            let ids: Vec<&str> = point
                .split('`')
                .skip(1)
                .step_by(2)
                .filter(|code| code.starts_with("Reason::"))
                .collect();
            assert_eq!(
                ids.len(),
                1,
                "each point of {HEAD} in docs/SPEC.md names exactly one Reason::…: {point}"
            );
            ids[0].to_owned()
        })
        .collect()
}

#[test]
fn the_exceptions_in_the_spec_are_those_in_the_code() {
    let spec = exceptions_in_the_spec();
    let in_spec: BTreeSet<&str> = spec.iter().map(String::as_str).collect();
    assert_eq!(
        in_spec.len(),
        spec.len(),
        "a reason stands twice in the list of docs/SPEC.md: {spec:?}"
    );
    let code: Vec<String> = Reason::ALL
        .iter()
        .map(|reason| format!("Reason::{reason:?}"))
        .collect();
    let in_code: BTreeSet<&str> = code.iter().map(String::as_str).collect();
    let only_spec: Vec<&&str> = in_spec.difference(&in_code).collect();
    let only_code: Vec<&&str> = in_code.difference(&in_spec).collect();
    assert!(
        only_spec.is_empty() && only_code.is_empty(),
        "docs/SPEC.md (\"Ausnahmen von der Werkzeugregel\") and Reason in \
         crates/mimir-ui/src/triggers.rs disagree: only in SPEC {only_spec:?}, only in \
         the code {only_code:?}"
    );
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
        parity(triggers::ssh_page_event(
            &SshPageEvent::HooksSetUpRequested { id: "p".into() }
        )),
        Parity::Exception(Reason::Hooks)
    ));
}

#[test]
fn only_the_user_isolates_a_pane_and_answers_a_client() {
    for id in [
        "workspace::ToggleIsolation",
        "workspace::AllowAi",
        "workspace::RefuseAi",
        "workspace::ShowQuestions",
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
    assert!(names(triggers::terminal_event(
        &TerminalViewEvent::DetachRequested
    ))
    .contains(&"detach_pane"));
}

#[test]
fn the_record_of_a_pane_from_its_menu_and_its_key_is_what_read_record_reads() {
    // docs/SPEC.md, "Aufzeichnung der Agenten", "Weitere Wege zur Seite
    // eines Panes": the entry of the context menu and Ctrl+Shift+H lead to
    // the page "Verlauf" of a pane, as the action in the agent panel does.
    let id = triggers::terminal_event(&TerminalViewEvent::RecordRequested);
    assert!(
        names(id).contains(&"read_record"),
        "{id} should name read_record"
    );
    for id in ["menu:terminal.record", "workspace::ShowRecord"] {
        assert_eq!(names(id), ["read_record"], "{id}");
    }
    let key = triggers::by_id("workspace::ShowRecord").expect("on the list");
    assert_eq!(key.shortcuts, ["keys.show_record"]);
    assert!(shortcuts::all()
        .iter()
        .any(|shortcut| shortcut.keys == "ctrl-shift-h" && shortcut.label == "keys.show_record"));
}

// Fails if the entry for "resume" or the one for reading the list on the
// page Sessions in `ALL` of `src/triggers.rs` names a tool again instead of
// the exception `Reason::IsolatedSessions` (both tools are held back), if
// either tool leaves `CLIENT_ONLY`, or if the key of the page is not the
// one of the list of shortcuts.
#[test]
fn the_page_of_earlier_sessions_has_its_tools() {
    // docs/SPEC.md, "Seite Sitzungen: frühere Sitzungen fortsetzen" and
    // "Werkzeuge für frühere Sitzungen".
    let resume = triggers::sessions_page_event(&SessionsPageEvent::ResumeRequested {
        profile: None,
        project: "-home-u-proj".into(),
        session: "0b7d1c9e".into(),
        pane: None,
    });
    // Resuming is the user's alone (docs/SPEC.md, "Ausnahmen von der
    // Werkzeugregel").
    assert!(matches!(
        parity(resume),
        Parity::Exception(Reason::IsolatedSessions)
    ));
    // So is the list: the user's own view, told to no client.
    let list = triggers::sessions_page_event(&SessionsPageEvent::ListRequested(None));
    assert!(matches!(
        parity(list),
        Parity::Exception(Reason::IsolatedSessions)
    ));
    // Leaving the page stays with the user, as for every page.
    assert!(matches!(
        parity(triggers::sessions_page_event(&SessionsPageEvent::Closed)),
        Parity::Exception(Reason::PageStaysWithUser)
    ));
    // The page comes out by its key, from the overview, and for a client
    // by show_page.
    for id in [
        "workspace::OpenSessions",
        triggers::overview_page_event(&OverviewPageEvent::SessionsRequested),
    ] {
        assert_eq!(names(id), ["show_page"], "{id}");
    }
    let key = triggers::by_id("workspace::OpenSessions").expect("on the list");
    assert_eq!(key.shortcuts, ["keys.open_sessions"]);
    assert!(shortcuts::all()
        .iter()
        .any(|shortcut| shortcut.keys == "ctrl-shift-g" && shortcut.label == "keys.open_sessions"));
    // Both tools exist, and neither matches a trigger, because it refuses
    // every call; each says so.
    let alone = |name: &str| {
        triggers::client_only()
            .iter()
            .find(|only| only.tool == name)
    };
    for name in ["list_agent_sessions", "resume_agent_session"] {
        assert!(Tool::NAMES.contains(&name), "{name}");
        let held_back = alone(name).expect("listed for clients alone");
        assert!(held_back.reason.contains("refuses every call"), "{name}");
    }
}

// Fails if the entries for the page of sessions in general in `ALL` of
// `src/triggers.rs` go or change: the entry in the foot opens the page as
// `show_page` does, and a session that runs leads to its pane as
// `focus_pane` does.
#[test]
fn the_sessions_in_the_foot_have_their_entries() {
    let parity = |id: &str| &triggers::by_id(id).expect("on the list").parity;
    let names = |id: &str| match parity(id) {
        Parity::Tools(tools) => tools.to_vec(),
        other => panic!("{id}: {other:?}"),
    };
    let foot = triggers::sidebar_event(&SidebarEvent::SessionsRequested);
    assert_eq!(names(foot), ["show_page"]);
    let pane = triggers::sessions_page_event(&SessionsPageEvent::PaneRequested(PaneId(3)));
    assert_eq!(names(pane), ["focus_pane"]);
}

// Fails if a tab of the strip at the top of the window (or a key that walks
// the tabs) leads anywhere but where `focus_pane` leads, if the count of the
// tabs without a slot leads elsewhere than the lamp and the overview of the
// sidebar do, or if anything about the window itself gets a tool: moving,
// resizing, minimising, maximising, closing it and choosing who draws its
// bar (docs/SPEC.md, "Fensterleiste und Tabs der Agenten").
#[test]
fn a_tab_of_the_strip_does_what_focus_pane_does_and_the_window_itself_has_no_tool() {
    use mimir_ui::window_bar::{Control, Gesture, WindowBar};
    for id in [
        "agent_tabs::NextAgent",
        "agent_tabs::PreviousAgent",
        triggers::agent_tab(),
    ] {
        assert_eq!(names(id), ["focus_pane"], "{id}");
    }
    assert_eq!(names(triggers::agent_tabs_more(true)), ["show_inbox"]);
    assert_eq!(
        names(triggers::agent_tabs_more(false)),
        names(triggers::sidebar_event(&SidebarEvent::OverviewRequested))
    );
    let of_the_window = [
        Control::Minimise,
        Control::Maximise,
        Control::Restore,
        Control::LeaveFullscreen,
        Control::Close,
    ]
    .map(triggers::window_control)
    .into_iter()
    .chain(
        [Gesture::Move, Gesture::Resize, Gesture::Menu, Gesture::Zoom]
            .map(triggers::window_gesture),
    )
    .chain([triggers::settings_page_event(
        &SettingsPageEvent::WindowBarChosen(WindowBar::Mimir),
    )]);
    for id in of_the_window {
        assert!(
            matches!(parity(id), Parity::Exception(Reason::WindowFrame)),
            "{id} is the window's own"
        );
    }
    // The keys are the ones the list of the shortcuts shows.
    for (id, label, keys) in [
        (
            "agent_tabs::NextAgent",
            "keys.next_agent",
            mimir_ui::agent_tabs::NEXT_KEYS,
        ),
        (
            "agent_tabs::PreviousAgent",
            "keys.previous_agent",
            mimir_ui::agent_tabs::PREVIOUS_KEYS,
        ),
    ] {
        let entry = triggers::by_id(id).expect("on the list");
        assert_eq!(entry.shortcuts, [label]);
        assert!(shortcuts::all()
            .iter()
            .any(|shortcut| shortcut.keys == keys && shortcut.label == label));
    }
    // Mimir's own keys: Ctrl and Shift, so that no key of a shell is taken.
    for keys in [
        mimir_ui::agent_tabs::NEXT_KEYS,
        mimir_ui::agent_tabs::PREVIOUS_KEYS,
    ] {
        assert!(keys.starts_with("ctrl-shift-"), "{keys}");
    }
}
