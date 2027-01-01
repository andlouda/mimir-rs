//! Every function a user can trigger in the window, with the tools of the
//! control interface that do the same, or the reason why there is none.
//!
//! `docs/SPEC.md` ("Eingebaute KI und Steuerschnittstelle") asks that every
//! function the user can trigger with the mouse or the keyboard gets a tool
//! with a level, unless it stands on a list of exceptions with a reason.
//! This is that list, and the only one. `tests/parity.rs` holds it against
//! the code: every action GPUI knows, every key binding the window
//! registers and every shortcut the settings page shows must be on it.
//!
//! What a click or a menu entry does reaches the window as an event or a
//! button of its own. The functions at the end of this file match those
//! exhaustively, so that a new event or button does not build until it is
//! given an entry, and every id they return is checked against the list
//! when the crate is built ([`on_list!`]).
//!
//! An entry is one of:
//! - [`Parity::Tools`]: these tools let a client do the same.
//! - [`Parity::Exception`]: no tool, for a [`Reason`] decided in
//!   `docs/SPEC.md` or `docs/BLOCKED.md`.
//! - [`Parity::Missing`] and [`Parity::Partly`]: a known gap. The test
//!   counts them; a new gap fails it until it is written down there and in
//!   `docs/BLOCKED.md`.
//!
//! Ids: an action is named as GPUI names it (`workspace::SplitRight`).
//! Everything else starts with what it is: `key:` (a shortcut the window
//! handles without a key binding), `click:` (a button), `menu:` (an entry
//! of a menu), `pointer:` (a gesture of the mouse) or `event:` (what a
//! page, the sidebar or a pane asks of its owner).

use crate::agent_panel::AgentPanelEvent;
use crate::ai_page::AiPageEvent;
use crate::audit_page::AuditPageEvent;
use crate::hooks_page::{BarChange, HooksPageEvent};
use crate::inbox::InboxEvent;
use crate::known_hosts_page::KnownHostsEvent;
use crate::markdown::MarkdownEvent;
use crate::overview_page::{OverviewPageEvent, OverviewView};
use crate::record_page::RecordPageEvent;
use crate::sessions_page::SessionsPageEvent;
use crate::settings_page::{PresetRequest, SettingsPageEvent};
use crate::sidebar::{Choice, SidebarEvent};
use crate::ssh_page::SshPageEvent;
use crate::terminal::{CloseChoice, TerminalViewEvent};
use crate::vault_page::VaultPageEvent;
use crate::window_bar::{Control, Gesture};
use crate::workspace::HeaderButton;

/// One function the user can trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trigger {
    /// What it is; see the head of this file for the form.
    pub id: &'static str,
    /// The translation keys of the shortcuts the settings page lists for
    /// it (`shortcuts::Shortcut::label`). Empty if the page lists none.
    pub shortcuts: &'static [&'static str],
    pub parity: Parity,
}

/// What a client can do in place of a trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    /// These tools (names as in `Tool::NAMES`) do the same.
    Tools(&'static [&'static str]),
    /// These tools do the same for a part; for the rest there is none yet.
    /// A known gap.
    Partly {
        tools: &'static [&'static str],
        missing: &'static str,
    },
    /// No tool, on purpose.
    Exception(Reason),
    /// No tool and no reason against one: a known gap. The text says what
    /// is missing.
    Missing(&'static str),
}

/// Why a function of the window has no tool. Each reason is a decision in
/// `docs/SPEC.md` or `docs/BLOCKED.md`; [`Reason::source`] names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Everything at the vault.
    Vault,
    /// Mimir's SSH keys: making, listing, choosing, deleting them and
    /// putting a public key on a host.
    SshKeys,
    /// Hooks of Claude Code, here and on hosts.
    Hooks,
    /// Switching the record of the agents, its level, deleting it, and
    /// reading it for a whole host.
    Record,
    /// Isolating a pane and ending its isolation.
    Isolation,
    /// Answering the question of an AI client.
    ClientQuestion,
    /// What a client may do: access, levels, rules, known hosts, the
    /// developer mode, connected clients.
    ClientRights,
    /// Making, changing, deleting and taking over SSH profiles.
    Profiles,
    /// The known hosts, and what is done about a host key that changed.
    HostKeys,
    /// The user's SSH keys.
    SshFiles,
    /// What the agent of a pane said.
    AgentWords,
    /// Leaving a page.
    PageStaysWithUser,
    /// Moving the keyboard, a cursor or the view; pressing what has the
    /// keyboard; editing a text field; reports of the mouse.
    WayOfTheHand,
    /// The log.
    AuditLog,
    /// The clipboard.
    Clipboard,
    /// Files of this machine dropped onto a pane.
    LocalFiles,
    /// An answer to a question Mimir put to the user about a step the user
    /// began.
    OwnQuestion,
    /// Installing tmux on a host.
    RootOnHost,
    /// Something the window reports by itself.
    NotUserTriggered,
    /// Resuming an earlier session of an agent.
    IsolatedSessions,
    /// The window itself: moving, resizing, minimising, maximising and
    /// closing it, and choosing who draws its bar.
    WindowFrame,
}

const PARITY_DECISIONS: &str =
    "docs/BLOCKED.md, \"Paritätstest der Werkzeuge: Entscheidungen beim Bau\"";

impl Reason {
    /// Every reason.
    pub const ALL: [Reason; 21] = [
        Reason::Vault,
        Reason::SshKeys,
        Reason::Hooks,
        Reason::Record,
        Reason::Isolation,
        Reason::ClientQuestion,
        Reason::ClientRights,
        Reason::Profiles,
        Reason::HostKeys,
        Reason::SshFiles,
        Reason::AgentWords,
        Reason::PageStaysWithUser,
        Reason::WayOfTheHand,
        Reason::AuditLog,
        Reason::Clipboard,
        Reason::LocalFiles,
        Reason::OwnQuestion,
        Reason::RootOnHost,
        Reason::NotUserTriggered,
        Reason::IsolatedSessions,
        Reason::WindowFrame,
    ];

    /// Why there is no tool.
    pub const fn text(self) -> &'static str {
        match self {
            Reason::SshKeys => {
                "Mimir's SSH keys open hosts. No tool makes, lists, chooses or deletes \
                 one, writes a public key into a pane or reads a private key or an SSH \
                 file; the private part stays in the vault or on the hardware key, and \
                 putting a key on a host is the user's alone."
            }
            Reason::Vault => {
                "Everything at the vault carries a secret or leads to one. No tool opens \
                 or locks the vault, reads, lists, changes, deletes or exports it or \
                 anything in it, not even the names of the kept secrets; its page, \
                 keeping and forgetting a secret at a profile and everything at the \
                 hardware key are the user's alone."
            }
            Reason::Hooks => {
                "A hook runs commands with the user's rights; a client that could read \
                 or set hooks could widen its own rights."
            }
            Reason::Record => {
                "A client reads the record of the agents only with read_record, for a \
                 pane it may see. No tool switches the record or its level, reads its \
                 settings or deletes it, and none reads the record of a whole host: it \
                 holds the panes the user isolated. Nor does a tool seal or remove the \
                 plain record beside the vault: removing would take away what an AI \
                 did, and sealing needs the open vault."
            }
            Reason::Isolation => {
                "Only the user isolates a pane or ends its isolation, in the window; no \
                 tool can change it."
            }
            Reason::ClientQuestion => {
                "Only the user answers the question of an AI client, by a click or with \
                 Ctrl+Shift+Y and Ctrl+Shift+N; a client that could answer would \
                 confirm its own call."
            }
            Reason::ClientRights => {
                "Access, levels, rules, known hosts, the developer mode and the \
                 connected clients decide what a client may do. Only the user changes \
                 them, and no tool reads the rules: a client never widens its own rights."
            }
            Reason::Profiles => {
                "A client that could make, change, copy, delete or take over profiles \
                 could set a target of its choice and have itself connected there; one \
                 that could take over known hosts could have a host of its choice \
                 trusted."
            }
            Reason::HostKeys => {
                "Comparing the fingerprint of a host is all that keeps somebody from \
                 posing as it. No tool reads the known hosts, removes an old entry or \
                 accepts a host key: a client that could would take that guard away, \
                 and the files say which machines the user knows."
            }
            Reason::SshFiles => {
                "Choosing a key lists the user's SSH files; no client may reach them."
            }
            Reason::AgentWords => {
                "What the agent of a pane said cannot yet be tied to that pane with \
                 certainty: it could come from the agent of an isolated pane. It stays \
                 in the agent panel, before the user's eyes."
            }
            Reason::PageStaysWithUser => {
                "A page the user has open stays open: a client takes neither the \
                 keyboard nor a page from the user. Leaving a page is the user's."
            }
            Reason::WayOfTheHand => {
                "Moving the keyboard, a cursor or the view, pressing the control that \
                 has the keyboard, editing a text field and reports of the mouse are the \
                 way of the user's hand, not a function; what they lead to is an entry \
                 of its own."
            }
            Reason::AuditLog => {
                "The log names the calls of every client, also those on isolated panes; \
                 a client that read it would learn which panes are isolated."
            }
            Reason::Clipboard => {
                "The clipboard is the user's: a client that filled it could plant what \
                 the user pastes next, one that read it could carry off what the user \
                 copied elsewhere. A client reads the same text with read_pane."
            }
            Reason::LocalFiles => {
                "Dropping files puts files of this machine on a host; a client that \
                 chose them could carry any file of the user anywhere."
            }
            Reason::OwnQuestion => {
                "The answer to a question Mimir puts to the user (before closing, \
                 pasting, ending a session) belongs to the step the user began; when a \
                 client takes the same step, the core asks the user itself."
            }
            Reason::RootOnHost => {
                "Installing tmux runs a command as root on a host; no client may do \
                 that."
            }
            Reason::NotUserTriggered => {
                "The window reports this by itself (the room a pane has, a remote it \
                 needs, a copy that was not whole); it is no function of the user."
            }
            Reason::IsolatedSessions => {
                "Which earlier sessions ran in an isolated pane cannot be decided soundly \
                 yet (four reviews in a row found ways around it; the design is parked): a \
                 client that was told of them or resumed one could learn or read what \
                 happened in isolation. Only the user sees the earlier sessions and \
                 resumes one, on the page of sessions; the tools list_agent_sessions and \
                 resume_agent_session are there and refuse every call."
            }
            Reason::WindowFrame => {
                "Moving, resizing, minimising, maximising and closing the window and \
                 choosing who draws its bar were the operating system's until Mimir drew \
                 the bar itself, and never a function of Mimir. The window is where the \
                 user sees and approves what a client does; a client that could hide or \
                 close it would take that place away."
            }
        }
    }

    /// Where the decision stands.
    pub const fn source(self) -> &'static str {
        match self {
            Reason::SshKeys => {
                "docs/SPEC.md, \"Ausnahmen von der Werkzeugregel\" (SSH-Schlüssel) and \
                 \"SSH-Schlüssel: auf dem Hardware-Schlüssel und im Tresor\" (decision of \
                 the owner of 21 December 2026)"
            }
            Reason::Vault => {
                "docs/SPEC.md, \"Ausnahmen von der Werkzeugregel\" (decision of the owner of \
                 21 December 2026: the whole vault); docs/BLOCKED.md, \"Entschieden am 20. \
                 Dezember 2026\" (Bekommt der Tresor Werkzeuge der Steuerschnittstelle?); \
                 docs/SPEC.md, \"Werkzeuge für SSH\" (alles am Tresor)"
            }
            Reason::Hooks => {
                "docs/SPEC.md, \"Keine Werkzeuge für Hooks\"; docs/BLOCKED.md, \"Hooks, \
                 Manager, Seite Hooks, Ordner: Entscheidungen beim Planen\", 8."
            }
            Reason::Record => {
                "docs/SPEC.md, \"Aufzeichnung der Agenten\" (\"Werkzeug für KI-Clients\", \
                 \"Isolierte Panes\") and \"Keine Werkzeuge für Hooks\""
            }
            Reason::Isolation => "docs/SPEC.md, \"Isolierte Panes\"",
            Reason::ClientQuestion => {
                "docs/SPEC.md, \"Rückbestätigung\" and \"Erlaubnisse, die bleiben\""
            }
            Reason::ClientRights => {
                "docs/SPEC.md, \"Erlaubnisse, die bleiben\", \"Entwicklermodus\" and \
                 \"Werkzeuge, die Adressen öffnen\""
            }
            Reason::Profiles => {
                "docs/BLOCKED.md, \"Entschieden am 20. Dezember 2026\" (Welche \
                 SSH-Funktionen bekommen ein Werkzeug?); docs/SPEC.md, \"Werkzeuge für SSH\""
            }
            Reason::HostKeys => {
                "docs/SPEC.md, \"Ausnahmen von der Werkzeugregel\" and \"Seite 'Bekannte \
                 Hosts' und ein geänderter Host-Schlüssel\" (decision D12 of the owner of 22 \
                 December 2026)"
            }
            Reason::SshFiles => "docs/SPEC.md, \"Kein Zugriff auf SSH-Dateien\"",
            Reason::AgentWords => {
                "docs/BLOCKED.md, \"Entschieden am 20. Dezember 2026\" (Darf ein KI-Client \
                 lesen, was der Agent in einem Pane gesagt hat?); docs/SPEC.md, \
                 \"Werkzeug für Agenten\""
            }
            Reason::PageStaysWithUser => {
                "docs/SPEC.md, \"Werkzeuge für Inbox, Agent-Panel und Schriftgröße\" \
                 (show_inbox); docs/BLOCKED.md, \"Paritätstest der Werkzeuge: \
                 Entscheidungen beim Bau\""
            }
            Reason::WayOfTheHand => {
                "docs/BLOCKED.md, \"Maus beim Programm: Entscheidungen beim Bau\", 7.; \
                 docs/BLOCKED.md, \"Paritätstest der Werkzeuge: Entscheidungen beim Bau\""
            }
            Reason::AuditLog => {
                "docs/SPEC.md, \"Isolierte Panes\"; docs/BLOCKED.md, \"Paritätstest der \
                 Werkzeuge: Entscheidungen beim Bau\""
            }
            Reason::Clipboard | Reason::LocalFiles | Reason::NotUserTriggered => PARITY_DECISIONS,
            Reason::OwnQuestion => {
                "docs/BLOCKED.md, \"Rückfrage beim Schließen und Pane trennen: \
                 Entscheidungen beim Bau\"; docs/BLOCKED.md, \"Paritätstest der \
                 Werkzeuge: Entscheidungen beim Bau\""
            }
            Reason::RootOnHost => "docs/BLOCKED.md, \"tmux fehlt: Entscheidungen beim Bau\", 1.",
            Reason::IsolatedSessions => {
                "docs/SPEC.md, \"Ausnahmen von der Werkzeugregel\" (Frühere Sitzungen) \
                 and \"Werkzeuge für frühere Sitzungen\"; docs/BLOCKED.md, \
                 \"w-resume-5, Pforte\""
            }
            Reason::WindowFrame => {
                "docs/SPEC.md, \"Ausnahmen von der Werkzeugregel\" (Das Fenster selbst) and \
                 \"Fensterleiste und Tabs der Agenten\"; docs/BLOCKED.md, \"Fensterleiste und \
                 Tabs der Agenten\""
            }
        }
    }
}

/// A tool that no trigger of the window matches, with the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientOnly {
    pub tool: &'static str,
    pub reason: &'static str,
}

/// What the window shows at all times needs no trigger to be seen: the
/// user reads it, a client asks for it.
const SHOWN: &str = "Reads what the window shows the user at all times (sidebar, \
                     headers, inbox lamp); seeing needs no trigger.";

const CLIENT_ONLY: &[ClientOnly] = &[
    ClientOnly {
        tool: "list_panes",
        reason: SHOWN,
    },
    ClientOnly {
        tool: "list_profiles",
        reason: SHOWN,
    },
    ClientOnly {
        tool: "list_host_sessions",
        reason: SHOWN,
    },
    ClientOnly {
        tool: "list_folders",
        reason: SHOWN,
    },
    ClientOnly {
        tool: "read_agent",
        reason: SHOWN,
    },
    ClientOnly {
        tool: "read_inbox",
        reason: SHOWN,
    },
    ClientOnly {
        tool: "list_forwards",
        reason: "Reads the port forwards the page SSH shows the user at the profile whose \
                 forwards stand; seeing needs no trigger.",
    },
    ClientOnly {
        tool: "wait_for",
        reason: "A client cannot watch the window as the user does; it waits for a \
                 change instead.",
    },
    ClientOnly {
        tool: "current_access",
        reason: "The page AI shows the user what clients may do; a client asks for \
                 what it may do itself.",
    },
    ClientOnly {
        tool: "list_agent_sessions",
        reason: "Held back: the gate refuses every call of it, so no trigger of the window \
                 matches it. The earlier sessions are the user's own view, on the page of \
                 sessions, until Mimir can decide soundly which of them ran isolated.",
    },
    ClientOnly {
        tool: "resume_agent_session",
        reason: "Held back: the gate refuses every call of it, so no trigger of the window \
                 matches it. Resuming a session is the user's alone until Mimir can decide \
                 soundly which sessions ran isolated.",
    },
    ClientOnly {
        tool: "list_pane_rights",
        reason: "Reads for the panes a client may see what the page AI shows the user at \
                 each pane, without which permissions were given, and which sets of approvals \
                 are on, without their rules; it switches nothing.",
    },
    ClientOnly {
        tool: "end_auto_mode",
        reason: "Half of the user's switch for auto mode of a pane: a client may say the no, \
                 never the yes. The user's own switch does both and is a right \
                 (workspace::ToggleAutoMode), so it names no tool.",
    },
    ClientOnly {
        tool: "held_call",
        reason: "Lists the calls of an agent that Mimir's checking hook holds, and answers \
                 one for another agent. The user answers the same question in the bar of \
                 the window, with the answers of every question there \
                 (workspace::AllowAi, workspace::RefuseAi), which name no tool: they answer \
                 whichever question stands.",
    },
];

/// Namespaces of actions that GPUI registers by itself, with the reason
/// they are not functions of Mimir.
pub const FOREIGN_NAMESPACES: &[(&str, &str)] = &[(
    "zed",
    "GPUI's own NoAction and Unbind: they take a key binding away and do nothing.",
)];

// Shorthands for the list.
const fn tools(names: &'static [&'static str]) -> Parity {
    Parity::Tools(names)
}
const VAULT: Parity = Parity::Exception(Reason::Vault);
const SSH_KEYS: Parity = Parity::Exception(Reason::SshKeys);
const HOOKS: Parity = Parity::Exception(Reason::Hooks);
const RECORD: Parity = Parity::Exception(Reason::Record);
const READ_RECORD: Parity = tools(&["read_record"]);
const RIGHTS: Parity = Parity::Exception(Reason::ClientRights);
const PROFILES: Parity = Parity::Exception(Reason::Profiles);
const HOST_KEYS: Parity = Parity::Exception(Reason::HostKeys);
const AGENT_WORDS: Parity = Parity::Exception(Reason::AgentWords);
const LEAVE_PAGE: Parity = Parity::Exception(Reason::PageStaysWithUser);
const HAND: Parity = Parity::Exception(Reason::WayOfTheHand);
const AUDIT: Parity = Parity::Exception(Reason::AuditLog);
const CLIPBOARD: Parity = Parity::Exception(Reason::Clipboard);
const OWN_QUESTION: Parity = Parity::Exception(Reason::OwnQuestion);
const NOT_USER: Parity = Parity::Exception(Reason::NotUserTriggered);
const WINDOW: Parity = Parity::Exception(Reason::WindowFrame);

const FOCUS: Parity = tools(&["focus_pane"]);
const READ_BACK: Parity = tools(&["read_pane"]);
const OPEN_ADDRESS: Parity = tools(&["open_link", "open_reference"]);
const AGENT_PANEL: Parity = tools(&["show_agent_panel", "hide_agent_panel"]);
const OVERVIEWS: Parity = tools(&["show_terminal_overview", "show_agent_overview"]);

const SHOW_PAGE: Parity = tools(&["show_page"]);
const FOLD: Parity = tools(&["fold_group"]);
const SIDEBAR: Parity = tools(&["show_sidebar", "hide_sidebar"]);

const fn entry(id: &'static str, parity: Parity) -> Trigger {
    Trigger {
        id,
        shortcuts: &[],
        parity,
    }
}

const fn shown(id: &'static str, shortcuts: &'static [&'static str], parity: Parity) -> Trigger {
    Trigger {
        id,
        shortcuts,
        parity,
    }
}

const ALL: &[Trigger] = &[
    // The window: key bindings of the workspace.
    shown(
        "workspace::SplitRight",
        &["keys.split_right"],
        tools(&["open_pane"]),
    ),
    shown(
        "workspace::SplitDown",
        &["keys.split_down"],
        tools(&["open_pane"]),
    ),
    shown(
        "workspace::ClosePane",
        &["keys.close_pane"],
        tools(&["close_pane"]),
    ),
    // The one switch, "AI may work": the owner's, never a client's
    // (docs/SPEC.md, "Zwei Arten von Panes: offen und geschlossen").
    shown(
        "workspace::ToggleAutoMode",
        &["keys.toggle_auto_mode"],
        RIGHTS,
    ),
    shown(
        "workspace::EndAllAutoMode",
        &["keys.end_all_auto_mode"],
        RIGHTS,
    ),
    shown(
        "workspace::ToggleSidebar",
        &["keys.toggle_sidebar"],
        SIDEBAR,
    ),
    shown(
        "workspace::ToggleAgentPanel",
        &["keys.toggle_agent_panel"],
        AGENT_PANEL,
    ),
    shown(
        "workspace::MinimizePane",
        &["keys.minimize_pane"],
        tools(&["minimize_pane"]),
    ),
    shown(
        "workspace::RestorePane",
        &["keys.restore_pane"],
        tools(&["restore_pane"]),
    ),
    shown(
        "workspace::ZoomPane",
        &["keys.zoom_pane"],
        tools(&["zoom_pane"]),
    ),
    shown(
        "workspace::RenamePane",
        &["keys.rename_pane"],
        tools(&["name_pane"]),
    ),
    shown(
        "workspace::OpenSettings",
        &["keys.open_settings"],
        SHOW_PAGE,
    ),
    shown("workspace::OpenSsh", &["keys.open_ssh"], SHOW_PAGE),
    shown("workspace::OpenAudit", &["keys.open_audit"], SHOW_PAGE),
    shown("workspace::OpenVault", &["keys.open_vault"], VAULT),
    // The page "Sessions": show_page brings it out for a client.
    shown(
        "workspace::OpenSessions",
        &["keys.open_sessions"],
        SHOW_PAGE,
    ),
    shown(
        "workspace::ToggleIsolation",
        &["keys.toggle_isolation"],
        Parity::Exception(Reason::Isolation),
    ),
    // The page "Verlauf" of the active pane: a client reads the same
    // record with read_record, for a pane it may see.
    shown("workspace::ShowRecord", &["keys.show_record"], READ_RECORD),
    shown(
        "workspace::AllowAi",
        &["keys.ai_allow"],
        Parity::Exception(Reason::ClientQuestion),
    ),
    shown(
        "workspace::RefuseAi",
        &["keys.ai_refuse"],
        Parity::Exception(Reason::ClientQuestion),
    ),
    shown(
        "workspace::ShowQuestions",
        &["keys.ai_show_questions"],
        Parity::Exception(Reason::ClientQuestion),
    ),
    // Hides words at the user's screen and changes nothing they stand for.
    shown("message::CloseMessage", &["keys.close_message"], HAND),
    shown("workspace::Pane1", &["keys.pane_by_digit"], FOCUS),
    entry("workspace::Pane2", FOCUS),
    entry("workspace::Pane3", FOCUS),
    entry("workspace::Pane4", FOCUS),
    entry("workspace::Pane5", FOCUS),
    entry("workspace::Pane6", FOCUS),
    entry("workspace::Pane7", FOCUS),
    entry("workspace::Pane8", FOCUS),
    entry("workspace::Pane9", FOCUS),
    shown("workspace::FocusLeft", &["keys.focus_left"], FOCUS),
    shown("workspace::FocusRight", &["keys.focus_right"], FOCUS),
    shown("workspace::FocusUp", &["keys.focus_up"], FOCUS),
    shown("workspace::FocusDown", &["keys.focus_down"], FOCUS),
    // Shortcuts the window handles without a key binding.
    shown("key:keys.escape", &["keys.escape"], LEAVE_PAGE),
    shown(
        "key:keys.agent_panel_back",
        &["keys.agent_panel_back"],
        FOCUS,
    ),
    // A pane.
    shown("terminal::Copy", &["keys.copy"], CLIPBOARD),
    shown("terminal::Paste", &["keys.paste"], tools(&["write_text"])),
    shown(
        "terminal::ScrollPageUp",
        &["keys.scroll_page_up"],
        READ_BACK,
    ),
    shown(
        "terminal::ScrollPageDown",
        &["keys.scroll_page_down"],
        READ_BACK,
    ),
    shown("terminal::Search", &["keys.search"], READ_BACK),
    entry("terminal::SearchOlder", READ_BACK),
    entry("terminal::SearchNewer", READ_BACK),
    entry("terminal::CopyLastOutput", CLIPBOARD),
    entry("terminal::CopyAsOneLine", CLIPBOARD),
    shown("terminal::ShowMenu", &["keys.pane_menu"], HAND),
    entry("menu:terminal.copy-address", CLIPBOARD),
    entry("menu:terminal.copy", CLIPBOARD),
    entry("menu:terminal.copy-one-line", CLIPBOARD),
    entry("menu:terminal.copy-raw", CLIPBOARD),
    entry("menu:terminal.paste", tools(&["write_text"])),
    entry("menu:terminal.copy-output", CLIPBOARD),
    entry("menu:terminal.rename-pane", tools(&["name_pane"])),
    entry("menu:terminal.detach-pane", tools(&["detach_pane"])),
    entry("menu:terminal.simple-commands", RIGHTS),
    entry("menu:terminal.auto-mode", RIGHTS),
    entry("menu:terminal.auto-all-off", RIGHTS),
    // "Record" in the menu of a pane: the page "Verlauf" of that pane, as
    // the action in the agent panel.
    entry("menu:terminal.record", READ_RECORD),
    entry("pointer:click-pane", FOCUS),
    // The strip at the top of the window (`workspace/titlebar.rs`). A tab
    // gives its pane the keyboard as its line in the sidebar does, and so
    // do the two keys that walk the tabs.
    shown("agent_tabs::NextAgent", &["keys.next_agent"], FOCUS),
    shown("agent_tabs::PreviousAgent", &["keys.previous_agent"], FOCUS),
    entry("click:agent-tab", FOCUS),
    // The count of the tabs without a slot: the inbox where one of them
    // waits, as the lamp of the sidebar; the overview otherwise.
    entry("click:agent-tabs.more-waiting", tools(&["show_inbox"])),
    entry("click:agent-tabs.more", OVERVIEWS),
    // The corner of that strip (`workspace/corner.rs`): its control puts
    // the sidebar away and its mark brings it back, as the key does. The
    // lamp that stands there while the sidebar is away leads to the inbox,
    // as the lamp of the sidebar.
    entry("click:corner.hide-sidebar", SIDEBAR),
    entry("click:corner.show-sidebar", SIDEBAR),
    entry("click:corner.lamp", tools(&["show_inbox"])),
    // The window itself, where Mimir draws its bar: what the operating
    // system's bar did.
    entry("click:window.minimise", WINDOW),
    entry("click:window.maximise", WINDOW),
    entry("click:window.restore", WINDOW),
    entry("click:window.leave-fullscreen", WINDOW),
    entry("click:window.close", WINDOW),
    entry("pointer:window.move", WINDOW),
    entry("pointer:window.resize", WINDOW),
    entry("pointer:window.menu", WINDOW),
    entry("pointer:window.zoom", WINDOW),
    entry("pointer:terminal-select-and-middle-paste", CLIPBOARD),
    entry("pointer:terminal-wheel", READ_BACK),
    entry("pointer:terminal-mouse-reports", HAND),
    entry("click:paste-question.answer", OWN_QUESTION),
    entry(
        "event:TerminalViewEvent.Input",
        tools(&["write_text", "send_key", "send_enter", "run_command"]),
    ),
    entry("event:TerminalViewEvent.Paste", tools(&["write_text"])),
    entry("event:TerminalViewEvent.PasteImage", CLIPBOARD),
    entry(
        "event:TerminalViewEvent.FilesDropped",
        Parity::Exception(Reason::LocalFiles),
    ),
    entry("event:TerminalViewEvent.OutputIncomplete", NOT_USER),
    entry("event:TerminalViewEvent.LinkChosen", OPEN_ADDRESS),
    entry("event:TerminalViewEvent.RemoteWanted", NOT_USER),
    // Mimir's SSH keys (docs/SPEC.md, "SSH-Schlüssel"): the pane menu, its
    // picker and the keys on the page SSH are the user's alone.
    entry("event:TerminalViewEvent.PublicKeyRequested", SSH_KEYS),
    // The answer to the question about other keys of the SSH settings: the
    // user's alone (docs/SPEC.md, "Nur der gewählte Schlüssel"); no AI
    // client chooses which keys a login may offer.
    entry("event:TerminalViewEvent.KeysAnswered", SSH_KEYS),
    // The yes to where a profile without a seal that counts leads: the
    // user's alone (docs/SPEC.md, "Dein eigenes Verbinden mit einem Profil
    // ohne gültiges Siegel").
    entry("event:TerminalViewEvent.WayAnswered", RIGHTS),
    // "Understood" under the line that names the key that got in.
    entry("click:logged-in.dismiss", HAND),
    // "Understood" under the line about the forwarded SSH agent.
    entry("click:agent-forward.read", HAND),
    entry("event:SshPageEvent.MakeVaultKeyRequested", SSH_KEYS),
    entry("event:SshPageEvent.MakeHardwareKeyRequested", SSH_KEYS),
    entry("event:SshPageEvent.DeleteKeyRequested", SSH_KEYS),
    entry("event:SshPageEvent.KeyIntoPaneRequested", SSH_KEYS),
    // Closed to AI or open, from the menu of a pane and by the word in its
    // header: the owner's alone, as its key.
    entry(
        "event:TerminalViewEvent.IsolationRequested",
        Parity::Exception(Reason::Isolation),
    ),
    entry("click:header.access", Parity::Exception(Reason::Isolation)),
    entry("event:TerminalViewEvent.AutoModeRequested", RIGHTS),
    entry("event:TerminalViewEvent.AutoAllOffRequested", RIGHTS),
    entry(
        "event:TerminalViewEvent.RenameRequested",
        tools(&["name_pane"]),
    ),
    entry(
        "event:TerminalViewEvent.CloseConfirmed",
        tools(&["close_pane"]),
    ),
    entry(
        "event:TerminalViewEvent.DetachRequested",
        tools(&["detach_pane"]),
    ),
    entry("event:TerminalViewEvent.RecordRequested", READ_RECORD),
    entry("event:TerminalViewEvent.Resize", NOT_USER),
    entry("event:TerminalViewEvent.CopyLeftOut", NOT_USER),
    entry("click:close-question.close", tools(&["close_pane"])),
    entry("click:close-question.detach", tools(&["detach_pane"])),
    entry("click:close-question.cancel", OWN_QUESTION),
    // The header of a pane, and the arrangement.
    entry("click:header.agent-panel", AGENT_PANEL),
    entry("click:header.split-right", tools(&["open_pane"])),
    entry("click:header.split-down", tools(&["open_pane"])),
    entry("click:header.zoom", tools(&["zoom_pane"])),
    entry("click:header.minimize", tools(&["minimize_pane"])),
    entry("click:header.close", tools(&["close_pane"])),
    // A border between panes, and the edges of the sidebar and of the
    // agent panel.
    entry(
        "pointer:drag-divider",
        tools(&["resize_split", "set_width"]),
    ),
    entry("pointer:drag-pane-header", tools(&["move_pane"])),
    // Bars in the window.
    entry(
        "click:question-bar.answer",
        Parity::Exception(Reason::ClientQuestion),
    ),
    // Hides the question or brings it back: nothing is answered.
    entry(
        "click:question-bar.hide",
        Parity::Exception(Reason::ClientQuestion),
    ),
    entry(
        "click:question-bar.show",
        Parity::Exception(Reason::ClientQuestion),
    ),
    entry("click:tmux-offer", Parity::Exception(Reason::RootOnHost)),
    // The bar that asks before an isolation is lifted or simple commands
    // run unasked (`workspace/confirm_lift.rs`): the user's alone, as
    // what it confirms.
    entry(
        "click:lift-bar.answer",
        Parity::Exception(Reason::Isolation),
    ),
    entry("click:hooks-offer", HOOKS),
    entry("click:notice.dismiss", HAND),
    // The sidebar.
    shown("sidebar::MoveUp", &["keys.sidebar_up"], HAND),
    shown("sidebar::MoveDown", &["keys.sidebar_down"], HAND),
    shown("sidebar::Activate", &["keys.sidebar_choose"], HAND),
    shown("sidebar::Fold", &["keys.sidebar_fold"], FOLD),
    shown("sidebar::Unfold", &["keys.sidebar_unfold"], FOLD),
    // On a host by its profile, on this machine by `local`.
    shown(
        "sidebar::AskToEnd",
        &["keys.sidebar_end"],
        tools(&["end_host_session"]),
    ),
    shown("sidebar::TakeBack", &["keys.sidebar_keep"], OWN_QUESTION),
    entry("sidebar::ShowChoices", HAND),
    entry("sidebar::RenameFolder", tools(&["rename_folder"])),
    shown(
        "sidebar::FolderUp",
        &["keys.sidebar_folder_up"],
        tools(&["move_folder"]),
    ),
    shown(
        "sidebar::FolderDown",
        &["keys.sidebar_folder_down"],
        tools(&["move_folder"]),
    ),
    entry(
        "click:sidebar-choice.into-new-folder",
        tools(&["create_folder", "move_to_folder"]),
    ),
    entry("click:sidebar-choice.into", tools(&["move_to_folder"])),
    entry(
        "click:sidebar-choice.out-of-folder",
        tools(&["move_to_folder"]),
    ),
    entry("click:sidebar-choice.rename", tools(&["rename_folder"])),
    entry("click:sidebar-choice.up", tools(&["move_folder"])),
    entry("click:sidebar-choice.down", tools(&["move_folder"])),
    entry("click:sidebar-choice.remove", tools(&["remove_folder"])),
    entry(
        "click:sidebar-choice.confirm-remove",
        tools(&["remove_folder"]),
    ),
    entry("event:SidebarEvent.PaneChosen", FOCUS),
    entry("event:SidebarEvent.InboxRequested", tools(&["show_inbox"])),
    entry("event:SidebarEvent.OverviewRequested", OVERVIEWS),
    // The entry of the sessions in the foot opens their page.
    entry("event:SidebarEvent.SessionsRequested", SHOW_PAGE),
    entry("event:SidebarEvent.SettingsRequested", SHOW_PAGE),
    entry("event:SidebarEvent.AiRequested", RIGHTS),
    entry("event:SidebarEvent.HooksRequested", HOOKS),
    entry("event:SidebarEvent.SshRequested", SHOW_PAGE),
    entry("event:SidebarEvent.AuditRequested", SHOW_PAGE),
    entry("event:SidebarEvent.VaultRequested", VAULT),
    entry(
        "event:SidebarEvent.SessionOpenRequested",
        tools(&["open_host_session"]),
    ),
    entry(
        "event:SidebarEvent.SessionEndRequested",
        tools(&["end_host_session"]),
    ),
    entry(
        "event:SidebarEvent.ConnectRequested",
        tools(&["connect_profile"]),
    ),
    entry(
        "event:SidebarEvent.FolderCreateRequested",
        tools(&["create_folder", "move_to_folder"]),
    ),
    entry(
        "event:SidebarEvent.FolderRenameRequested",
        tools(&["rename_folder"]),
    ),
    entry(
        "event:SidebarEvent.FolderMoveRequested",
        tools(&["move_folder"]),
    ),
    entry(
        "event:SidebarEvent.FolderRemoveRequested",
        tools(&["remove_folder"]),
    ),
    entry(
        "event:SidebarEvent.PaneFolderRequested",
        tools(&["move_to_folder"]),
    ),
    entry(
        "event:SidebarEvent.FolderPlaceRequested",
        tools(&["move_folder"]),
    ),
    // The agent panel and the answers in it.
    shown(
        "agent_panel::Close",
        &["keys.agent_panel_close"],
        tools(&["hide_agent_panel"]),
    ),
    shown("agent_panel::FocusNext", &["keys.agent_panel_next"], HAND),
    shown(
        "agent_panel::FocusPrevious",
        &["keys.agent_panel_previous"],
        HAND,
    ),
    shown("agent_panel::Press", &["keys.agent_panel_choose"], HAND),
    shown(
        "agent_panel::ToNewest",
        &["keys.agent_panel_newest"],
        AGENT_WORDS,
    ),
    entry("agent_panel::ToOldest", AGENT_WORDS),
    entry("agent_panel::ScrollUp", AGENT_WORDS),
    entry("agent_panel::ScrollDown", AGENT_WORDS),
    shown(
        "agent_panel::PageUp",
        &["keys.agent_panel_page_up"],
        AGENT_WORDS,
    ),
    shown(
        "agent_panel::PageDown",
        &["keys.agent_panel_page_down"],
        AGENT_WORDS,
    ),
    shown("agent_panel::CopySelection", &["keys.copy"], CLIPBOARD),
    shown(
        "agent_panel::CopyAnswer",
        &["keys.agent_panel_copy_answer"],
        CLIPBOARD,
    ),
    entry("event:AgentPanelEvent.Closed", tools(&["hide_agent_panel"])),
    entry("event:AgentPanelEvent.LinkChosen", OPEN_ADDRESS),
    // "Verlauf" in the head of the agent panel: the record of the active
    // pane, which a client reads with read_record.
    entry("event:AgentPanelEvent.RecordRequested", READ_RECORD),
    entry("markdown::Copy", CLIPBOARD),
    entry("event:MarkdownEvent.LinkChosen", OPEN_ADDRESS),
    entry("event:MarkdownEvent.LinkPointed", HAND),
    entry("event:MarkdownEvent.Pressed", HAND),
    // The inbox, in the place of the agent panel.
    entry("inbox::Close", tools(&["hide_agent_panel"])),
    entry("inbox::Next", HAND),
    entry("inbox::Previous", HAND),
    entry("inbox::Choose", FOCUS),
    entry("event:InboxEvent.Chosen", FOCUS),
    entry("event:InboxEvent.Closed", tools(&["hide_agent_panel"])),
    // The page Overview.
    entry("overview_page::Close", LEAVE_PAGE),
    entry("overview_page::FocusNext", HAND),
    entry("overview_page::FocusPrevious", HAND),
    entry("overview_page::Next", HAND),
    entry("overview_page::Previous", HAND),
    entry("overview_page::Choose", FOCUS),
    entry("overview_page::SwitchView", OVERVIEWS),
    entry("event:OverviewPageEvent.Closed", LEAVE_PAGE),
    entry("event:OverviewPageEvent.Chosen", FOCUS),
    entry(
        "event:OverviewPageEvent.ViewChosen.Terminals",
        tools(&["show_terminal_overview"]),
    ),
    entry(
        "event:OverviewPageEvent.ViewChosen.Agents",
        tools(&["show_agent_overview"]),
    ),
    // "Earlier sessions" in the band of the overview: the page Sessions.
    entry("event:OverviewPageEvent.SessionsRequested", SHOW_PAGE),
    // The page Sessions (docs/SPEC.md, "Seite Sitzungen: frühere Sitzungen
    // fortsetzen"). Reading the list and resuming a session are the
    // user's alone: both tools for earlier sessions are held back and
    // refuse every call (`Reason::IsolatedSessions`).
    entry("sessions_page::Close", LEAVE_PAGE),
    entry("sessions_page::FocusNext", HAND),
    entry("sessions_page::FocusPrevious", HAND),
    entry("sessions_page::Press", HAND),
    entry("sessions_page::RowUp", HAND),
    entry("sessions_page::RowDown", HAND),
    entry("sessions_page::PageUp", HAND),
    entry("sessions_page::PageDown", HAND),
    entry("event:SessionsPageEvent.Closed", LEAVE_PAGE),
    // A session that runs leads to its pane.
    entry("event:SessionsPageEvent.PaneRequested", FOCUS),
    entry(
        "event:SessionsPageEvent.ListRequested",
        Parity::Exception(Reason::IsolatedSessions),
    ),
    entry(
        "event:SessionsPageEvent.ResumeRequested",
        Parity::Exception(Reason::IsolatedSessions),
    ),
    // The page Settings.
    entry("settings_page::Close", LEAVE_PAGE),
    entry("settings_page::FocusNext", HAND),
    entry("settings_page::FocusPrevious", HAND),
    entry("settings_page::Smaller", tools(&["set_text_size"])),
    entry("settings_page::Larger", tools(&["set_text_size"])),
    entry("event:SettingsPageEvent.Closed", LEAVE_PAGE),
    entry(
        "event:SettingsPageEvent.TextSizeChosen",
        tools(&["set_text_size"]),
    ),
    entry("settings_page::Press", HAND),
    // What holds, compared with a settings preset: it changes what the page
    // shows and nothing else. No tool, all the same: the page names the
    // chosen preset and says whether the developer mode is on, and no client
    // is told either (docs/SPEC.md, "Einstellungsvorlagen").
    entry("settings_page::PreviousPreset", RIGHTS),
    entry("settings_page::NextPreset", RIGHTS),
    entry("click:settings.preset", RIGHTS),
    // Applying one, and the user's own: they set what a client may do.
    entry("settings_page::ApplyPreset", RIGHTS),
    entry("event:PresetRequest.Apply", RIGHTS),
    entry("event:PresetRequest.Save", RIGHTS),
    entry("event:PresetRequest.Rename", RIGHTS),
    entry("event:PresetRequest.Delete", RIGHTS),
    // The bar with everything a preset opens (`workspace/presets.rs`).
    entry("click:preset-bar.answer", RIGHTS),
    entry("event:SettingsPageEvent.CopyProfilesRequested", PROFILES),
    // What panes run in: a pane without a box reaches every other, so it is
    // the user's to say (docs/SPEC.md, "Laufzeit eines Panes").
    entry("event:SettingsPageEvent.PaneRuntimeChosen", RIGHTS),
    entry("event:SettingsPageEvent.PaneWithoutBoxRequested", RIGHTS),
    // Who draws the bar of the window: a thing of the window itself.
    entry("event:SettingsPageEvent.WindowBarChosen", WINDOW),
    // The button that shows the whole list of what Mimir is built from in
    // the place of the page's content, and closes it: it changes what the
    // page shows and nothing else. A client reads the same list with
    // `mimir --third-party`.
    entry("click:settings.built-from", HAND),
    // The page SSH.
    entry("ssh_page::Close", LEAVE_PAGE),
    entry("ssh_page::FocusNext", HAND),
    entry("ssh_page::FocusPrevious", HAND),
    entry("ssh_page::Press", HAND),
    entry("ssh_page::Previous", HAND),
    entry("ssh_page::Next", HAND),
    entry("click:ssh-page.profile-form", PROFILES),
    entry("event:SshPageEvent.Closed", LEAVE_PAGE),
    entry(
        "event:SshPageEvent.ConnectRequested",
        tools(&["connect_profile"]),
    ),
    entry("event:SshPageEvent.SaveRequested", PROFILES),
    entry("event:SshPageEvent.DeleteRequested", PROFILES),
    entry("event:SshPageEvent.ForgetSecretRequested", VAULT),
    entry(
        "event:SshPageEvent.KeysRequested",
        Parity::Exception(Reason::SshFiles),
    ),
    // Taking over from the old Mimir: its profiles and its known hosts.
    entry("event:SshPageEvent.ImportRequested", PROFILES),
    entry("event:SshPageEvent.HooksSetUpRequested", HOOKS),
    // The page Known hosts, from the page SSH and from the line in a pane
    // whose host sent another key (docs/SPEC.md, "Seite 'Bekannte Hosts'").
    entry("event:SshPageEvent.KnownHostsRequested", HOST_KEYS),
    entry("click:pane-unreached.known-hosts", HOST_KEYS),
    entry("known_hosts_page::Close", LEAVE_PAGE),
    entry("known_hosts_page::FocusNext", HAND),
    entry("known_hosts_page::FocusPrevious", HAND),
    entry("known_hosts_page::Press", HAND),
    entry("known_hosts_page::ScrollUp", HAND),
    entry("known_hosts_page::ScrollDown", HAND),
    entry("known_hosts_page::PageUp", HAND),
    entry("known_hosts_page::PageDown", HAND),
    entry("event:KnownHostsEvent.Closed", LEAVE_PAGE),
    entry("event:KnownHostsEvent.RefreshRequested", HOST_KEYS),
    entry("event:KnownHostsEvent.RemoveRequested", HOST_KEYS),
    entry("event:KnownHostsEvent.ConfirmRequested", HOST_KEYS),
    entry("event:KnownHostsEvent.CommandCopied", CLIPBOARD),
    // "Connect again": the login of the profile in a new pane, where `ssh`
    // asks the user about the new key.
    entry(
        "event:KnownHostsEvent.ConnectRequested",
        tools(&["connect_profile"]),
    ),
    // "Test connection" (docs/SPEC.md, "Verbindung testen"): the login of
    // a profile in a pane the user sees, which is what connect_profile
    // does (level 4, asked every time, never for a server). A tool of its
    // own would give a client nothing more (docs/BLOCKED.md, "Verbindung
    // testen, Profil duplizieren, known_hosts: Entscheidungen beim Bau").
    // "Duplicate" opens the form of a new profile: the profile form.
    entry(
        "event:SshPageEvent.TestRequested",
        tools(&["connect_profile"]),
    ),
    // The offer to test after a profile was switched to a key of Mimir's,
    // and closing it.
    entry(
        "click:connection-test-offer.test",
        tools(&["connect_profile"]),
    ),
    entry("click:connection-test-offer.close", HAND),
    // "Forward" and "End" at the port forwards of a profile. Typing the
    // ports is the way of the hand (the text fields); which forwards stand
    // a client reads with list_forwards.
    entry(
        "event:SshPageEvent.ForwardRequested",
        tools(&["add_forward"]),
    ),
    entry(
        "event:SshPageEvent.EndForwardRequested",
        tools(&["remove_forward"]),
    ),
    // The page Vault.
    entry("vault_page::Close", VAULT),
    entry("vault_page::FocusNext", HAND),
    entry("vault_page::FocusPrevious", HAND),
    entry("vault_page::Press", HAND),
    entry("vault_page::ScrollUp", HAND),
    entry("vault_page::ScrollDown", HAND),
    entry("vault_page::PageUp", HAND),
    entry("vault_page::PageDown", HAND),
    entry("vault_page::ScrollToTop", HAND),
    entry("vault_page::ScrollToBottom", HAND),
    entry("click:vault-page.controls", VAULT),
    entry("event:VaultPageEvent.Closed", VAULT),
    entry("event:VaultPageEvent.RightsRequested", RIGHTS),
    entry("event:VaultPageEvent.SetUpRequested", VAULT),
    entry("event:VaultPageEvent.UnlockRequested", VAULT),
    entry("event:VaultPageEvent.LockRequested", VAULT),
    entry("event:VaultPageEvent.GoneConfirmed", VAULT),
    entry("event:VaultPageEvent.ForgetRequested", VAULT),
    entry("event:VaultPageEvent.KeyStatusRequested", VAULT),
    entry("event:VaultPageEvent.UnlockWithKeyRequested", VAULT),
    // Any way in may set a further one (docs/SPEC.md, "Jeder Zugang
    // berechtigt"): by the user's hand and key alone.
    entry("event:VaultPageEvent.ProveForNewKeyRequested", VAULT),
    entry("event:VaultPageEvent.ProofForgotten", VAULT),
    entry("event:VaultPageEvent.SetMasterByKeyRequested", VAULT),
    entry("event:VaultPageEvent.AddKeyRequested", VAULT),
    entry("event:VaultPageEvent.RemoveWayRequested", VAULT),
    entry("event:VaultPageEvent.KeepOnlyRequested", VAULT),
    entry("event:VaultPageEvent.ChangePasswordRequested", VAULT),
    entry("event:VaultPageEvent.DeleteVaultRequested", VAULT),
    entry("event:VaultPageEvent.ExportRequested", VAULT),
    entry("event:VaultPageEvent.ImportReadRequested", VAULT),
    entry("event:VaultPageEvent.ImportRequested", VAULT),
    entry("event:VaultPageEvent.NewKeyAnswerRequested", VAULT),
    entry("event:VaultPageEvent.TakeOverRequested", VAULT),
    // The time without use after which the vault locks itself.
    entry("event:VaultPageEvent.AutoLockChosen", VAULT),
    // Opening the vault without the protection of the memory, for this
    // run (docs/SPEC.md, "Tresor ohne Schutz des Speichers"): a client
    // could take the protection away.
    entry("event:VaultPageEvent.OpenUnprotectedRequested", VAULT),
    // Making the seals anew takes the alarm away, and its fresh proof
    // never goes through a client (docs/SPEC.md, "Siegel neu anlegen").
    entry("event:VaultPageEvent.SealsAnewRequested", RIGHTS),
    // The sections and the explanations of every page that has them.
    entry("page_layout::NextSection", HAND),
    entry("page_layout::PreviousSection", HAND),
    entry("page_layout::ToggleExplanations", HAND),
    // Making the key of an orphaned record anew abandons what was recorded
    // sealed before, and its fresh proof never goes through a client
    // (docs/SPEC.md, "Schlüssel der Aufzeichnung neu anlegen").
    entry("event:VaultPageEvent.RecordKeyAnewRequested", VAULT),
    // The page AI.
    entry("ai_page::Close", LEAVE_PAGE),
    entry("ai_page::FocusNext", HAND),
    entry("ai_page::FocusPrevious", HAND),
    entry("ai_page::Press", HAND),
    entry("ai_page::ScrollUp", HAND),
    entry("ai_page::ScrollDown", HAND),
    entry("ai_page::PageUp", HAND),
    entry("ai_page::PageDown", HAND),
    entry("ai_page::ScrollToTop", HAND),
    entry("ai_page::ScrollToBottom", HAND),
    entry("click:ai-page.controls", RIGHTS),
    entry("event:AiPageEvent.Closed", LEAVE_PAGE),
    entry("event:AiPageEvent.AccessToggled", RIGHTS),
    entry("event:AiPageEvent.LevelsOn", RIGHTS),
    entry("event:AiPageEvent.LevelsOff", RIGHTS),
    entry("event:AiPageEvent.DisconnectRequested", RIGHTS),
    entry("event:AiPageEvent.LogRequested", SHOW_PAGE),
    entry("event:AiPageEvent.HooksRequested", HOOKS),
    entry("event:AiPageEvent.StateRequested", NOT_USER),
    entry("event:AiPageEvent.CommandCopied", CLIPBOARD),
    // The clients the user made and their keys: who gets in, and how far,
    // is the user's alone (docs/SPEC.md, "Schlüssel je KI-Client").
    entry("event:AiPageEvent.ClientCommandCopied", CLIPBOARD),
    entry("event:AiPageEvent.ClientAdded", RIGHTS),
    entry("event:AiPageEvent.ClientLevelChosen", RIGHTS),
    entry("event:AiPageEvent.ClientPinned", RIGHTS),
    entry("event:AiPageEvent.ClientUnpinned", RIGHTS),
    entry("event:AiPageEvent.ClientsChecked", RIGHTS),
    entry("event:AiPageEvent.ClientRemoved", RIGHTS),
    entry("event:AiPageEvent.RuleRemoved", RIGHTS),
    // At each pane of the page: isolated, simple commands unasked, and
    // taking away what was allowed for it.
    entry(
        "event:AiPageEvent.PaneIsolationToggled",
        Parity::Exception(Reason::Isolation),
    ),
    entry("event:AiPageEvent.PaneSimpleToggled", RIGHTS),
    entry("event:AiPageEvent.AutoModeAllOff", RIGHTS),
    // The one switch, "AI may work": the owner's, never a client's
    // (docs/SPEC.md, "Zwei Arten von Panes: offen und geschlossen").
    entry("event:AiPageEvent.OpenToggled", RIGHTS),
    entry("event:AiPageEvent.PanePermissionsTaken", RIGHTS),
    entry("event:AiPageEvent.PaneLevelChosen", RIGHTS),
    // Sets of approvals: making, changing and switching one gives a right,
    // so no client may (docs/SPEC.md, "Freigabe-Sets").
    entry("event:AiPageEvent.PaneSetToggled", RIGHTS),
    entry("event:AiPageEvent.SetAdded", RIGHTS),
    entry("event:AiPageEvent.SetImportRequested", RIGHTS),
    entry("event:AiPageEvent.SetExportRequested", RIGHTS),
    entry("event:AiPageEvent.SetConfirmed", RIGHTS),
    entry("event:AiPageEvent.SetRemoved", RIGHTS),
    entry("event:AiPageEvent.SetRuleRemoved", RIGHTS),
    entry("event:AiPageEvent.DeveloperChanged", RIGHTS),
    // Seals over rights entries: confirming one grants a right, so no
    // client may (docs/SPEC.md, "Siegel über Einträge").
    entry("event:AiPageEvent.SealConfirmed", RIGHTS),
    entry("event:AiPageEvent.SealDiscarded", RIGHTS),
    entry("event:AiPageEvent.LimitLifted", RIGHTS),
    // Sealing at once what counted before a vault was set up grants, so no
    // client may (docs/SPEC.md, "Ohne Tresor").
    entry("event:AiPageEvent.NotedSealed", RIGHTS),
    entry("event:AiPageEvent.VaultRequested", VAULT),
    entry("event:AiPageEvent.VaultGoneConfirmed", VAULT),
    entry("event:AiPageEvent.SealsAnewRequested", RIGHTS),
    // The page Hooks.
    entry("hooks_page::Close", LEAVE_PAGE),
    entry("hooks_page::FocusNext", HAND),
    entry("hooks_page::FocusPrevious", HAND),
    entry("hooks_page::Press", HAND),
    entry("click:hooks-page.controls", HOOKS),
    entry("event:HooksPageEvent.Closed", LEAVE_PAGE),
    entry("event:HooksPageEvent.LinkChosen", tools(&["open_link"])),
    entry("event:HooksPageEvent.HostsReadRequested", HOOKS),
    entry("event:HooksPageEvent.HostReadRequested", HOOKS),
    entry("event:HooksPageEvent.HostPlanRequested", HOOKS),
    entry("event:HooksPageEvent.HostApplyRequested", HOOKS),
    entry("event:HooksPageEvent.HostPlanDropped", HOOKS),
    entry("event:HooksPageEvent.HostOutcomeClosed", HOOKS),
    // The level of the record of a host or of this machine (the three
    // buttons, the warning before prompts and its answers), and "Verlauf"
    // for a whole host or this machine.
    // What the checking hook bars is part of what a client may not change.
    entry("event:HooksPageEvent.BarListAdded", RIGHTS),
    entry("event:HooksPageEvent.BarListNamed", RIGHTS),
    entry("event:HooksPageEvent.BarListRemoved", RIGHTS),
    entry("event:HooksPageEvent.BarRuleAdded", RIGHTS),
    entry("event:HooksPageEvent.BarRuleRemoved", RIGHTS),
    entry("event:HooksPageEvent.LocalOnlyBar", RIGHTS),
    entry("event:HooksPageEvent.LocalAsks", RIGHTS),
    entry("event:HooksPageEvent.RecordLevelChosen", RECORD),
    entry("event:HooksPageEvent.RecordRequested", RECORD),
    // The page Verlauf ("Aufzeichnung der Agenten").
    entry("record_page::Close", LEAVE_PAGE),
    entry("record_page::FocusNext", HAND),
    entry("record_page::FocusPrevious", HAND),
    entry("record_page::Press", HAND),
    entry("record_page::Previous", HAND),
    entry("record_page::Next", HAND),
    entry("record_page::ScrollUp", HAND),
    entry("record_page::ScrollDown", HAND),
    entry("record_page::PageUp", HAND),
    entry("record_page::PageDown", HAND),
    // The filter, the search, "Clear" and "Show older": a client reads the
    // entries with read_record and picks what it wants itself.
    entry("click:record-page.filter", READ_RECORD),
    entry("click:record-page.copy", CLIPBOARD),
    // "Delete …", "No, keep" and "Yes, delete for good".
    entry("click:record-page.delete", RECORD),
    // "Seal it with the vault", "Remove it", "No, keep it" and "Yes,
    // remove it" for the plain record beside the vault: they change how
    // the record of what the AI did is kept, or remove it.
    entry("click:record-page.plain", RECORD),
    // "Set up a vault", while there is none: the page of the vault.
    entry("click:record-page.vault", VAULT),
    entry("event:RecordPageEvent.Closed", LEAVE_PAGE),
    // Reading again; for a whole host or this machine the page is only
    // reached by event:HooksPageEvent.RecordRequested, an exception.
    entry("event:RecordPageEvent.RefreshRequested", READ_RECORD),
    entry("event:RecordPageEvent.DeleteRequested", RECORD),
    entry("event:RecordPageEvent.SealPlainRequested", RECORD),
    entry("event:RecordPageEvent.RemovePlainRequested", RECORD),
    entry("event:RecordPageEvent.VaultRequested", VAULT),
    // What "Copy the list" put on the clipboard, told to the window so
    // that a lock of the vault can take it away again.
    entry("event:RecordPageEvent.Copied", CLIPBOARD),
    // The page Log.
    entry("audit_page::Close", LEAVE_PAGE),
    entry("audit_page::FocusNext", HAND),
    entry("audit_page::FocusPrevious", HAND),
    entry("audit_page::Press", HAND),
    entry("audit_page::Previous", HAND),
    entry("audit_page::Next", HAND),
    entry("audit_page::ScrollUp", HAND),
    entry("audit_page::ScrollDown", HAND),
    entry("audit_page::PageUp", HAND),
    entry("audit_page::PageDown", HAND),
    entry("audit_page::ScrollToTop", HAND),
    entry("audit_page::ScrollToBottom", HAND),
    entry("click:audit-page.filter", AUDIT),
    entry("event:AuditPageEvent.Closed", LEAVE_PAGE),
    entry("event:AuditPageEvent.RefreshRequested", AUDIT),
    // The text field, wherever it stands (the name of a pane or a folder,
    // the fields of the pages). What it is for is the entry of its owner.
    entry("text_field::MoveLeft", HAND),
    entry("text_field::MoveRight", HAND),
    entry("text_field::MoveWordLeft", HAND),
    entry("text_field::MoveWordRight", HAND),
    entry("text_field::MoveHome", HAND),
    entry("text_field::MoveEnd", HAND),
    entry("text_field::SelectLeft", HAND),
    entry("text_field::SelectRight", HAND),
    entry("text_field::SelectWordLeft", HAND),
    entry("text_field::SelectWordRight", HAND),
    entry("text_field::SelectHome", HAND),
    entry("text_field::SelectEnd", HAND),
    entry("text_field::SelectAll", HAND),
    entry("text_field::DeleteBack", HAND),
    entry("text_field::DeleteForward", HAND),
    entry("text_field::DeleteWordBack", HAND),
    entry("text_field::DeleteWordForward", HAND),
    entry("text_field::Copy", CLIPBOARD),
    entry("text_field::Cut", CLIPBOARD),
    entry("text_field::Paste", CLIPBOARD),
    entry("text_field::Submit", HAND),
    entry("text_field::Cancel", HAND),
];

/// Every function the user can trigger, with its tools or its reason.
pub fn all() -> &'static [Trigger] {
    ALL
}

/// The tools that no trigger matches, each with its reason.
pub fn client_only() -> &'static [ClientOnly] {
    CLIENT_ONLY
}

/// The entry with this id.
pub fn by_id(id: &str) -> Option<&'static Trigger> {
    ALL.iter().find(|trigger| trigger.id == id)
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Whether an id is on the list; for [`on_list!`], at build time.
const fn listed(id: &str) -> bool {
    let mut index = 0;
    while index < ALL.len() {
        if same(ALL[index].id, id) {
            return true;
        }
        index += 1;
    }
    false
}

/// An id that must be on the list: the crate does not build otherwise.
macro_rules! on_list {
    ($id:literal) => {{
        const _: () = assert!(listed($id), concat!("not on the list of triggers: ", $id));
        $id
    }};
}

// What a click, a menu entry or a gesture leads to. Each match is
// exhaustive: a new button or event does not build until it has an entry.

/// The entry of a button in the header of a pane.
pub fn header_button(button: HeaderButton) -> &'static str {
    match button {
        HeaderButton::AgentPanel => on_list!("click:header.agent-panel"),
        HeaderButton::SplitRight => on_list!("click:header.split-right"),
        HeaderButton::SplitDown => on_list!("click:header.split-down"),
        HeaderButton::Zoom => on_list!("click:header.zoom"),
        HeaderButton::Minimize => on_list!("click:header.minimize"),
        HeaderButton::Close => on_list!("click:header.close"),
    }
}

/// The entry of an answer to the question before a pane is closed.
pub fn close_choice(choice: CloseChoice) -> &'static str {
    match choice {
        CloseChoice::Close => on_list!("click:close-question.close"),
        CloseChoice::Detach => on_list!("click:close-question.detach"),
        CloseChoice::Cancel => on_list!("click:close-question.cancel"),
    }
}

/// The entry of a choice under a pane or a folder in the sidebar.
pub fn sidebar_choice(choice: &Choice) -> &'static str {
    match choice {
        Choice::IntoNewFolder => on_list!("click:sidebar-choice.into-new-folder"),
        Choice::Into { .. } => on_list!("click:sidebar-choice.into"),
        Choice::OutOfFolder => on_list!("click:sidebar-choice.out-of-folder"),
        Choice::Rename => on_list!("click:sidebar-choice.rename"),
        Choice::Up => on_list!("click:sidebar-choice.up"),
        Choice::Down => on_list!("click:sidebar-choice.down"),
        Choice::Remove => on_list!("click:sidebar-choice.remove"),
        Choice::ConfirmRemove => on_list!("click:sidebar-choice.confirm-remove"),
    }
}

/// The entry of what the sidebar asks of the window: a click on a line,
/// on the foot, a drag.
pub fn sidebar_event(event: &SidebarEvent) -> &'static str {
    match event {
        SidebarEvent::PaneChosen(_) => on_list!("event:SidebarEvent.PaneChosen"),
        SidebarEvent::InboxRequested => on_list!("event:SidebarEvent.InboxRequested"),
        SidebarEvent::OverviewRequested => on_list!("event:SidebarEvent.OverviewRequested"),
        SidebarEvent::SessionsRequested => on_list!("event:SidebarEvent.SessionsRequested"),
        SidebarEvent::SettingsRequested => on_list!("event:SidebarEvent.SettingsRequested"),
        SidebarEvent::AiRequested => on_list!("event:SidebarEvent.AiRequested"),
        SidebarEvent::HooksRequested => on_list!("event:SidebarEvent.HooksRequested"),
        SidebarEvent::SshRequested => on_list!("event:SidebarEvent.SshRequested"),
        SidebarEvent::AuditRequested => on_list!("event:SidebarEvent.AuditRequested"),
        SidebarEvent::VaultRequested => on_list!("event:SidebarEvent.VaultRequested"),
        SidebarEvent::SessionOpenRequested { .. } => {
            on_list!("event:SidebarEvent.SessionOpenRequested")
        }
        SidebarEvent::SessionEndRequested { .. } => {
            on_list!("event:SidebarEvent.SessionEndRequested")
        }
        SidebarEvent::ConnectRequested { .. } => on_list!("event:SidebarEvent.ConnectRequested"),
        SidebarEvent::FolderCreateRequested { .. } => {
            on_list!("event:SidebarEvent.FolderCreateRequested")
        }
        SidebarEvent::FolderRenameRequested { .. } => {
            on_list!("event:SidebarEvent.FolderRenameRequested")
        }
        SidebarEvent::FolderMoveRequested { .. } => {
            on_list!("event:SidebarEvent.FolderMoveRequested")
        }
        SidebarEvent::FolderRemoveRequested { .. } => {
            on_list!("event:SidebarEvent.FolderRemoveRequested")
        }
        SidebarEvent::PaneFolderRequested { .. } => {
            on_list!("event:SidebarEvent.PaneFolderRequested")
        }
        SidebarEvent::FolderPlaceRequested { .. } => {
            on_list!("event:SidebarEvent.FolderPlaceRequested")
        }
    }
}

/// The entry of what a pane asks of the window.
pub fn terminal_event(event: &TerminalViewEvent) -> &'static str {
    match event {
        TerminalViewEvent::Input(_) => on_list!("event:TerminalViewEvent.Input"),
        TerminalViewEvent::Paste { .. } => on_list!("event:TerminalViewEvent.Paste"),
        TerminalViewEvent::PasteImage { .. } => on_list!("event:TerminalViewEvent.PasteImage"),
        TerminalViewEvent::FilesDropped(_) => on_list!("event:TerminalViewEvent.FilesDropped"),
        TerminalViewEvent::OutputIncomplete => {
            on_list!("event:TerminalViewEvent.OutputIncomplete")
        }
        TerminalViewEvent::LinkChosen(_) => on_list!("event:TerminalViewEvent.LinkChosen"),
        TerminalViewEvent::RemoteWanted => on_list!("event:TerminalViewEvent.RemoteWanted"),
        TerminalViewEvent::RenameRequested => on_list!("event:TerminalViewEvent.RenameRequested"),
        TerminalViewEvent::PublicKeyRequested => {
            on_list!("event:TerminalViewEvent.PublicKeyRequested")
        }
        TerminalViewEvent::IsolationRequested => {
            on_list!("event:TerminalViewEvent.IsolationRequested")
        }
        TerminalViewEvent::AutoModeRequested => {
            on_list!("event:TerminalViewEvent.AutoModeRequested")
        }
        TerminalViewEvent::AutoAllOffRequested => {
            on_list!("event:TerminalViewEvent.AutoAllOffRequested")
        }
        TerminalViewEvent::CloseConfirmed => on_list!("event:TerminalViewEvent.CloseConfirmed"),
        TerminalViewEvent::DetachRequested => on_list!("event:TerminalViewEvent.DetachRequested"),
        TerminalViewEvent::RecordRequested => on_list!("event:TerminalViewEvent.RecordRequested"),
        TerminalViewEvent::KeysAnswered { .. } => {
            on_list!("event:TerminalViewEvent.KeysAnswered")
        }
        TerminalViewEvent::WayAnswered { .. } => {
            on_list!("event:TerminalViewEvent.WayAnswered")
        }
        TerminalViewEvent::Resize { .. } => on_list!("event:TerminalViewEvent.Resize"),
        TerminalViewEvent::CopyLeftOut { .. } => {
            on_list!("event:TerminalViewEvent.CopyLeftOut")
        }
    }
}

/// The entry of what the agent panel asks of the window.
pub fn agent_panel_event(event: &AgentPanelEvent) -> &'static str {
    match event {
        AgentPanelEvent::Closed => on_list!("event:AgentPanelEvent.Closed"),
        AgentPanelEvent::LinkChosen(_) => on_list!("event:AgentPanelEvent.LinkChosen"),
        AgentPanelEvent::RecordRequested => on_list!("event:AgentPanelEvent.RecordRequested"),
    }
}

/// The entry of what the view of an answer asks of its owner.
pub fn markdown_event(event: &MarkdownEvent) -> &'static str {
    match event {
        MarkdownEvent::LinkChosen(_) => on_list!("event:MarkdownEvent.LinkChosen"),
        MarkdownEvent::LinkPointed(_) => on_list!("event:MarkdownEvent.LinkPointed"),
        MarkdownEvent::Pressed => on_list!("event:MarkdownEvent.Pressed"),
    }
}

/// The entry of what the inbox asks of the window.
pub fn inbox_event(event: &InboxEvent) -> &'static str {
    match event {
        InboxEvent::Chosen(_) => on_list!("event:InboxEvent.Chosen"),
        InboxEvent::Closed => on_list!("event:InboxEvent.Closed"),
    }
}

/// The entry of what the page Overview asks of the window.
pub fn overview_page_event(event: &OverviewPageEvent) -> &'static str {
    match event {
        OverviewPageEvent::Closed => on_list!("event:OverviewPageEvent.Closed"),
        OverviewPageEvent::Chosen(_) => on_list!("event:OverviewPageEvent.Chosen"),
        OverviewPageEvent::ViewChosen(OverviewView::Terminals) => {
            on_list!("event:OverviewPageEvent.ViewChosen.Terminals")
        }
        OverviewPageEvent::ViewChosen(OverviewView::Agents) => {
            on_list!("event:OverviewPageEvent.ViewChosen.Agents")
        }
        OverviewPageEvent::SessionsRequested => {
            on_list!("event:OverviewPageEvent.SessionsRequested")
        }
    }
}

/// The entry of what the page Sessions asks of the window.
pub fn sessions_page_event(event: &SessionsPageEvent) -> &'static str {
    match event {
        SessionsPageEvent::Closed => on_list!("event:SessionsPageEvent.Closed"),
        SessionsPageEvent::ListRequested(_) => {
            on_list!("event:SessionsPageEvent.ListRequested")
        }
        SessionsPageEvent::ResumeRequested { .. } => {
            on_list!("event:SessionsPageEvent.ResumeRequested")
        }
        SessionsPageEvent::PaneRequested(_) => on_list!("event:SessionsPageEvent.PaneRequested"),
    }
}

/// The entry of what the page Settings asks of the window.
pub fn settings_page_event(event: &SettingsPageEvent) -> &'static str {
    match event {
        SettingsPageEvent::Closed => on_list!("event:SettingsPageEvent.Closed"),
        SettingsPageEvent::TextSizeChosen(_) => on_list!("event:SettingsPageEvent.TextSizeChosen"),
        SettingsPageEvent::CopyProfilesRequested => {
            on_list!("event:SettingsPageEvent.CopyProfilesRequested")
        }
        SettingsPageEvent::PaneRuntimeChosen(_) => {
            on_list!("event:SettingsPageEvent.PaneRuntimeChosen")
        }
        SettingsPageEvent::PaneWithoutBoxRequested => {
            on_list!("event:SettingsPageEvent.PaneWithoutBoxRequested")
        }
        SettingsPageEvent::WindowBarChosen(_) => {
            on_list!("event:SettingsPageEvent.WindowBarChosen")
        }
    }
}

/// The entry of a click on the tab of an agent in the strip at the top of
/// the window.
pub fn agent_tab() -> &'static str {
    on_list!("click:agent-tab")
}

/// The entry of a click on the count of the tabs without a slot; `waits`:
/// one of them waits for the user.
pub fn agent_tabs_more(waits: bool) -> &'static str {
    if waits {
        on_list!("click:agent-tabs.more-waiting")
    } else {
        on_list!("click:agent-tabs.more")
    }
}

/// The entry of a click on the control in the corner of that strip, or on
/// the mark there while the sidebar is put away. `shows`: the click brings
/// the sidebar back.
pub fn corner_sidebar(shows: bool) -> &'static str {
    if shows {
        on_list!("click:corner.show-sidebar")
    } else {
        on_list!("click:corner.hide-sidebar")
    }
}

/// The entry of a click on the lamp that stands in that corner while the
/// sidebar is put away and somebody waits.
pub fn corner_lamp() -> &'static str {
    on_list!("click:corner.lamp")
}

/// The entry of a control of the window at the end of that strip.
pub fn window_control(control: Control) -> &'static str {
    match control {
        Control::Minimise => on_list!("click:window.minimise"),
        Control::Maximise => on_list!("click:window.maximise"),
        Control::Restore => on_list!("click:window.restore"),
        Control::LeaveFullscreen => on_list!("click:window.leave-fullscreen"),
        Control::Close => on_list!("click:window.close"),
    }
}

/// The entry of what the pointer does to the window on that strip and at
/// the edges of the window.
pub fn window_gesture(gesture: Gesture) -> &'static str {
    match gesture {
        Gesture::Move => on_list!("pointer:window.move"),
        Gesture::Resize => on_list!("pointer:window.resize"),
        Gesture::Menu => on_list!("pointer:window.menu"),
        Gesture::Zoom => on_list!("pointer:window.zoom"),
    }
}

/// The entry of what the page Settings asks about presets.
pub fn preset_request(request: &PresetRequest) -> &'static str {
    match request {
        PresetRequest::Apply(_) => on_list!("event:PresetRequest.Apply"),
        PresetRequest::Save { .. } => on_list!("event:PresetRequest.Save"),
        PresetRequest::Rename { .. } => on_list!("event:PresetRequest.Rename"),
        PresetRequest::Delete { .. } => on_list!("event:PresetRequest.Delete"),
    }
}

/// The entry of what the page SSH asks of the window.
pub fn ssh_page_event(event: &SshPageEvent) -> &'static str {
    match event {
        SshPageEvent::Closed => on_list!("event:SshPageEvent.Closed"),
        SshPageEvent::ConnectRequested { .. } => on_list!("event:SshPageEvent.ConnectRequested"),
        SshPageEvent::SaveRequested(_) => on_list!("event:SshPageEvent.SaveRequested"),
        SshPageEvent::DeleteRequested { .. } => on_list!("event:SshPageEvent.DeleteRequested"),
        SshPageEvent::ForgetSecretRequested { .. } => {
            on_list!("event:SshPageEvent.ForgetSecretRequested")
        }
        SshPageEvent::KeysRequested => on_list!("event:SshPageEvent.KeysRequested"),
        SshPageEvent::MakeVaultKeyRequested { .. } => {
            on_list!("event:SshPageEvent.MakeVaultKeyRequested")
        }
        SshPageEvent::MakeHardwareKeyRequested { .. } => {
            on_list!("event:SshPageEvent.MakeHardwareKeyRequested")
        }
        SshPageEvent::DeleteKeyRequested { .. } => {
            on_list!("event:SshPageEvent.DeleteKeyRequested")
        }
        SshPageEvent::KeyIntoPaneRequested { .. } => {
            on_list!("event:SshPageEvent.KeyIntoPaneRequested")
        }
        SshPageEvent::ImportRequested => on_list!("event:SshPageEvent.ImportRequested"),
        SshPageEvent::HooksSetUpRequested { .. } => {
            on_list!("event:SshPageEvent.HooksSetUpRequested")
        }
        SshPageEvent::ForwardRequested(_) => on_list!("event:SshPageEvent.ForwardRequested"),
        SshPageEvent::EndForwardRequested { .. } => {
            on_list!("event:SshPageEvent.EndForwardRequested")
        }
        SshPageEvent::TestRequested { .. } => on_list!("event:SshPageEvent.TestRequested"),
        SshPageEvent::KnownHostsRequested => on_list!("event:SshPageEvent.KnownHostsRequested"),
    }
}

/// The entry of "See the old entry" in the line of a pane whose host sent
/// another key than the known one.
pub fn unreached_known_hosts() -> &'static str {
    on_list!("click:pane-unreached.known-hosts")
}

/// The entry of what the page Known hosts asks of the window.
pub fn known_hosts_event(event: &KnownHostsEvent) -> &'static str {
    match event {
        KnownHostsEvent::Closed => on_list!("event:KnownHostsEvent.Closed"),
        KnownHostsEvent::RefreshRequested => on_list!("event:KnownHostsEvent.RefreshRequested"),
        KnownHostsEvent::RemoveRequested { .. } => {
            on_list!("event:KnownHostsEvent.RemoveRequested")
        }
        KnownHostsEvent::ConfirmRequested(_) => {
            on_list!("event:KnownHostsEvent.ConfirmRequested")
        }
        KnownHostsEvent::CommandCopied(_) => on_list!("event:KnownHostsEvent.CommandCopied"),
        KnownHostsEvent::ConnectRequested(_) => {
            on_list!("event:KnownHostsEvent.ConnectRequested")
        }
    }
}

/// The entry of a button of the offer to test the connection of a profile
/// that was just switched to a key of Mimir's.
pub fn connection_test_offer(test: bool) -> &'static str {
    if test {
        on_list!("click:connection-test-offer.test")
    } else {
        on_list!("click:connection-test-offer.close")
    }
}

/// The entry of the control that closes a message, wherever it stands
/// (`crate::closing`).
pub fn notice_dismiss() -> &'static str {
    on_list!("click:notice.dismiss")
}

/// The entry of "Understood" under the line that names the key that got
/// in.
pub fn logged_in_dismiss() -> &'static str {
    on_list!("click:logged-in.dismiss")
}

/// The entry of "Understood" under the line that says that a host is given
/// the user's SSH agent.
pub fn agent_forward_read() -> &'static str {
    on_list!("click:agent-forward.read")
}

/// The entry of what the page Vault asks of the window.
pub fn vault_page_event(event: &VaultPageEvent) -> &'static str {
    match event {
        VaultPageEvent::Closed => on_list!("event:VaultPageEvent.Closed"),
        VaultPageEvent::RightsRequested => on_list!("event:VaultPageEvent.RightsRequested"),
        VaultPageEvent::SetUpRequested(_) => on_list!("event:VaultPageEvent.SetUpRequested"),
        VaultPageEvent::UnlockRequested(_) => on_list!("event:VaultPageEvent.UnlockRequested"),
        VaultPageEvent::LockRequested => on_list!("event:VaultPageEvent.LockRequested"),
        VaultPageEvent::GoneConfirmed => on_list!("event:VaultPageEvent.GoneConfirmed"),
        VaultPageEvent::ForgetRequested { .. } => on_list!("event:VaultPageEvent.ForgetRequested"),
        VaultPageEvent::KeyStatusRequested => on_list!("event:VaultPageEvent.KeyStatusRequested"),
        VaultPageEvent::UnlockWithKeyRequested { .. } => {
            on_list!("event:VaultPageEvent.UnlockWithKeyRequested")
        }
        VaultPageEvent::ProveForNewKeyRequested { .. } => {
            on_list!("event:VaultPageEvent.ProveForNewKeyRequested")
        }
        VaultPageEvent::ProofForgotten => on_list!("event:VaultPageEvent.ProofForgotten"),
        VaultPageEvent::SetMasterByKeyRequested { .. } => {
            on_list!("event:VaultPageEvent.SetMasterByKeyRequested")
        }
        VaultPageEvent::AddKeyRequested { .. } => on_list!("event:VaultPageEvent.AddKeyRequested"),
        VaultPageEvent::KeepOnlyRequested { .. } => {
            on_list!("event:VaultPageEvent.KeepOnlyRequested")
        }
        VaultPageEvent::RemoveWayRequested { .. } => {
            on_list!("event:VaultPageEvent.RemoveWayRequested")
        }
        VaultPageEvent::ChangePasswordRequested { .. } => {
            on_list!("event:VaultPageEvent.ChangePasswordRequested")
        }
        VaultPageEvent::DeleteVaultRequested { .. } => {
            on_list!("event:VaultPageEvent.DeleteVaultRequested")
        }
        VaultPageEvent::ExportRequested { .. } => on_list!("event:VaultPageEvent.ExportRequested"),
        VaultPageEvent::ImportReadRequested { .. } => {
            on_list!("event:VaultPageEvent.ImportReadRequested")
        }
        VaultPageEvent::ImportRequested { .. } => on_list!("event:VaultPageEvent.ImportRequested"),
        VaultPageEvent::NewKeyAnswerRequested { .. } => {
            on_list!("event:VaultPageEvent.NewKeyAnswerRequested")
        }
        VaultPageEvent::TakeOverRequested { .. } => {
            on_list!("event:VaultPageEvent.TakeOverRequested")
        }
        VaultPageEvent::AutoLockChosen(_) => on_list!("event:VaultPageEvent.AutoLockChosen"),
        VaultPageEvent::OpenUnprotectedRequested => {
            on_list!("event:VaultPageEvent.OpenUnprotectedRequested")
        }
        VaultPageEvent::SealsAnewRequested { .. } => {
            on_list!("event:VaultPageEvent.SealsAnewRequested")
        }
        VaultPageEvent::RecordKeyAnewRequested { .. } => {
            on_list!("event:VaultPageEvent.RecordKeyAnewRequested")
        }
    }
}

/// The entry of what the page AI asks of the window.
pub fn ai_page_event(event: &AiPageEvent) -> &'static str {
    match event {
        AiPageEvent::Closed => on_list!("event:AiPageEvent.Closed"),
        AiPageEvent::AccessToggled(_) => on_list!("event:AiPageEvent.AccessToggled"),
        AiPageEvent::LevelsOn(_) => on_list!("event:AiPageEvent.LevelsOn"),
        AiPageEvent::LevelsOff => on_list!("event:AiPageEvent.LevelsOff"),
        AiPageEvent::DisconnectRequested => on_list!("event:AiPageEvent.DisconnectRequested"),
        AiPageEvent::LogRequested => on_list!("event:AiPageEvent.LogRequested"),
        AiPageEvent::HooksRequested => on_list!("event:AiPageEvent.HooksRequested"),
        AiPageEvent::StateRequested => on_list!("event:AiPageEvent.StateRequested"),
        AiPageEvent::CommandCopied => on_list!("event:AiPageEvent.CommandCopied"),
        AiPageEvent::ClientCommandCopied(_) => on_list!("event:AiPageEvent.ClientCommandCopied"),
        AiPageEvent::ClientAdded(..) => on_list!("event:AiPageEvent.ClientAdded"),
        AiPageEvent::ClientLevelChosen(..) => on_list!("event:AiPageEvent.ClientLevelChosen"),
        AiPageEvent::ClientPinned(..) => on_list!("event:AiPageEvent.ClientPinned"),
        AiPageEvent::ClientUnpinned(_) => on_list!("event:AiPageEvent.ClientUnpinned"),
        AiPageEvent::ClientsChecked => on_list!("event:AiPageEvent.ClientsChecked"),
        AiPageEvent::ClientRemoved(_) => on_list!("event:AiPageEvent.ClientRemoved"),
        AiPageEvent::RuleRemoved(_) => on_list!("event:AiPageEvent.RuleRemoved"),
        AiPageEvent::PaneIsolationToggled(_) => {
            on_list!("event:AiPageEvent.PaneIsolationToggled")
        }
        AiPageEvent::PaneSimpleToggled(_) => on_list!("event:AiPageEvent.PaneSimpleToggled"),
        AiPageEvent::AutoModeAllOff => on_list!("event:AiPageEvent.AutoModeAllOff"),
        AiPageEvent::OpenToggled => on_list!("event:AiPageEvent.OpenToggled"),
        AiPageEvent::PaneLevelChosen(_, _) => on_list!("event:AiPageEvent.PaneLevelChosen"),
        AiPageEvent::PaneSetToggled { .. } => on_list!("event:AiPageEvent.PaneSetToggled"),
        AiPageEvent::SetAdded(_) => on_list!("event:AiPageEvent.SetAdded"),
        AiPageEvent::SetImportRequested(_) => on_list!("event:AiPageEvent.SetImportRequested"),
        AiPageEvent::SetExportRequested(..) => {
            on_list!("event:AiPageEvent.SetExportRequested")
        }
        AiPageEvent::SetConfirmed(..) => on_list!("event:AiPageEvent.SetConfirmed"),
        AiPageEvent::SetRemoved(_) => on_list!("event:AiPageEvent.SetRemoved"),
        AiPageEvent::SetRuleRemoved { .. } => on_list!("event:AiPageEvent.SetRuleRemoved"),
        AiPageEvent::PanePermissionsTaken(_) => {
            on_list!("event:AiPageEvent.PanePermissionsTaken")
        }
        AiPageEvent::DeveloperChanged(..) => on_list!("event:AiPageEvent.DeveloperChanged"),
        AiPageEvent::SealConfirmed(..) => on_list!("event:AiPageEvent.SealConfirmed"),
        AiPageEvent::SealDiscarded(..) => on_list!("event:AiPageEvent.SealDiscarded"),
        AiPageEvent::LimitLifted(_) => on_list!("event:AiPageEvent.LimitLifted"),
        AiPageEvent::NotedSealed(_) => on_list!("event:AiPageEvent.NotedSealed"),
        AiPageEvent::VaultRequested => on_list!("event:AiPageEvent.VaultRequested"),
        AiPageEvent::VaultGoneConfirmed => on_list!("event:AiPageEvent.VaultGoneConfirmed"),
        AiPageEvent::SealsAnewRequested => on_list!("event:AiPageEvent.SealsAnewRequested"),
    }
}

/// The entry of what the page Hooks asks of the window.
pub fn hooks_page_event(event: &HooksPageEvent) -> &'static str {
    match event {
        HooksPageEvent::Closed => on_list!("event:HooksPageEvent.Closed"),
        HooksPageEvent::LinkChosen(_) => on_list!("event:HooksPageEvent.LinkChosen"),
        HooksPageEvent::HostsReadRequested => on_list!("event:HooksPageEvent.HostsReadRequested"),
        HooksPageEvent::HostReadRequested { .. } => {
            on_list!("event:HooksPageEvent.HostReadRequested")
        }
        HooksPageEvent::HostPlanRequested { .. } => {
            on_list!("event:HooksPageEvent.HostPlanRequested")
        }
        HooksPageEvent::HostApplyRequested { .. } => {
            on_list!("event:HooksPageEvent.HostApplyRequested")
        }
        HooksPageEvent::HostPlanDropped { .. } => on_list!("event:HooksPageEvent.HostPlanDropped"),
        HooksPageEvent::HostOutcomeClosed { .. } => {
            on_list!("event:HooksPageEvent.HostOutcomeClosed")
        }
        HooksPageEvent::RecordLevelChosen { .. } => {
            on_list!("event:HooksPageEvent.RecordLevelChosen")
        }
        HooksPageEvent::RecordRequested { .. } => on_list!("event:HooksPageEvent.RecordRequested"),
        HooksPageEvent::Bars(change) => match change {
            BarChange::ListAdded(_) => on_list!("event:HooksPageEvent.BarListAdded"),
            BarChange::ListNamed { .. } => on_list!("event:HooksPageEvent.BarListNamed"),
            BarChange::ListRemoved(_) => on_list!("event:HooksPageEvent.BarListRemoved"),
            BarChange::RuleAdded { .. } => on_list!("event:HooksPageEvent.BarRuleAdded"),
            BarChange::RuleRemoved { .. } => on_list!("event:HooksPageEvent.BarRuleRemoved"),
            BarChange::LocalOnlyBar(_) => on_list!("event:HooksPageEvent.LocalOnlyBar"),
            BarChange::LocalAsks => on_list!("event:HooksPageEvent.LocalAsks"),
        },
    }
}

/// The entry of what the page Verlauf asks of the window.
pub fn record_page_event(event: &RecordPageEvent) -> &'static str {
    match event {
        RecordPageEvent::Closed => on_list!("event:RecordPageEvent.Closed"),
        RecordPageEvent::RefreshRequested => on_list!("event:RecordPageEvent.RefreshRequested"),
        RecordPageEvent::DeleteRequested(_) => on_list!("event:RecordPageEvent.DeleteRequested"),
        RecordPageEvent::SealPlainRequested => {
            on_list!("event:RecordPageEvent.SealPlainRequested")
        }
        RecordPageEvent::RemovePlainRequested => {
            on_list!("event:RecordPageEvent.RemovePlainRequested")
        }
        RecordPageEvent::VaultRequested => on_list!("event:RecordPageEvent.VaultRequested"),
        RecordPageEvent::Copied => on_list!("event:RecordPageEvent.Copied"),
    }
}

/// The entry of what the page Log asks of the window.
pub fn audit_page_event(event: &AuditPageEvent) -> &'static str {
    match event {
        AuditPageEvent::Closed => on_list!("event:AuditPageEvent.Closed"),
        AuditPageEvent::RefreshRequested => on_list!("event:AuditPageEvent.RefreshRequested"),
    }
}
