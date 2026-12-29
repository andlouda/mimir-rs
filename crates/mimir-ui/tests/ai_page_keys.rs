//! The part of the page "AI" about the clients the user made
//! (`docs/SPEC.md`, "Schlüssel je KI-Client"): what a row says and offers,
//! what is typed for a new one, and a key that is shown once.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{px, size, Entity, Modifiers, TestAppContext, VisualTestContext};
use mimir_core::access::{ListedClient, MadeClient};
use mimir_core::client_keys::ClientKey;
use mimir_core::seal::SealState;
use mimir_proto::control::Level;
use mimir_ui::ai_page::{self, client_program_text, client_says, AiPage, AiPageEvent, AiState};

const ID: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
const OPEN: SealState = SealState::Open {
    rollback_checked: true,
};

fn listed(name: &str) -> ListedClient {
    ListedClient {
        id: ID.to_owned(),
        name: name.to_owned(),
        highest: Level::Navigate,
        program: None,
        made: 1_766_800_000_000,
        counts: true,
        spoke: None,
        key_file: Some("/k/a.key".into()),
    }
}

fn state(seals: SealState, clients: Vec<ListedClient>) -> AiState {
    AiState {
        enabled: true,
        socket: Some(PathBuf::from("/run/user/1000/mimir-rs/control.sock")),
        client_commands: [(ID.to_owned(), "claude mcp add … /k/a.key".to_owned())].into(),
        seals: Some(seals),
        ai_clients: clients,
        ..AiState::default()
    }
}

type Events = Rc<RefCell<Vec<AiPageEvent>>>;

fn open(
    cx: &mut TestAppContext,
    state: AiState,
    width: f32,
) -> (Entity<AiPage>, &mut VisualTestContext, Events) {
    cx.update(ai_page::init);
    let (page, cx) = cx.add_window_view(|_, cx| AiPage::new(state, cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &AiPageEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.simulate_resize(size(px(width), px(30_000.)));
    (page, cx, events)
}

fn is_shown(cx: &mut VisualTestContext, name: &'static str) -> bool {
    cx.debug_bounds(name).is_some()
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let place = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("the page shows no {name}"));
    cx.simulate_click(place.center(), Modifiers::none());
}

/// Fails if an action asks for something else than its row says, or if a row
/// leaves a narrow window.
#[gpui::test]
fn each_client_can_be_changed_and_removed_in_its_row(cx: &mut TestAppContext) {
    for width in [300., 1200.] {
        let mut client = listed("laptop");
        client.spoke = Some("/usr/bin/claude".to_owned());
        let (_page, cx, events) = open(cx, state(OPEN, vec![client]), width);
        for part in [
            "ai-key-client-0",
            "ai-keys-limits",
            "ai-key-client-0-level-4",
        ] {
            let painted = cx.debug_bounds(part).expect("it is shown");
            assert!(f32::from(painted.right()) <= width, "{part} at {width}");
        }
        assert!(!is_shown(cx, "ai-keys-none"));
        // The level it has is no wish.
        click(cx, "ai-key-client-0-level-2");
        click(cx, "ai-key-client-0-level-3");
        click(cx, "ai-key-client-0-pin");
        click(cx, "ai-key-client-0-copy");
        click(cx, "ai-key-client-0-remove");
        assert_eq!(
            *events.borrow(),
            [
                AiPageEvent::ClientLevelChosen(ID.to_owned(), Level::Write),
                AiPageEvent::ClientPinned(ID.to_owned(), "/usr/bin/claude".to_owned()),
                AiPageEvent::ClientCommandCopied(ID.to_owned()),
                AiPageEvent::ClientRemoved(ID.to_owned()),
            ],
            "{width}"
        );
    }
}

/// The vault is locked: what takes goes, what gives does not. Fails if a
/// client can be made or raised then.
#[gpui::test]
fn with_the_vault_locked_clients_are_only_lowered_and_removed(cx: &mut TestAppContext) {
    let mut client = listed("laptop");
    client.counts = false;
    client.program = Some("/usr/bin/claude".to_owned());
    let (_page, cx, events) = open(cx, state(SealState::Locked, vec![client]), 900.);
    assert!(is_shown(cx, "ai-keys-wait") && !is_shown(cx, "ai-keys-none"));
    assert!(!is_shown(cx, "ai-key-add") && !is_shown(cx, "ai-key-client-0-unpin"));
    click(cx, "ai-key-client-0-level-4");
    assert!(events.borrow().is_empty());
    click(cx, "ai-key-client-0-level-1");
    click(cx, "ai-key-client-0-remove");
    assert_eq!(
        *events.borrow(),
        [
            AiPageEvent::ClientLevelChosen(ID.to_owned(), Level::Read),
            AiPageEvent::ClientRemoved(ID.to_owned()),
        ]
    );
}

/// An entry nobody sealed offers nothing but its removal: a yes to it would
/// let in whoever wrote it.
#[gpui::test]
fn a_client_without_its_seal_can_only_be_removed(cx: &mut TestAppContext) {
    let mut client = listed("laptop");
    client.counts = false;
    client.spoke = Some("/usr/bin/claude".to_owned());
    let (_page, cx, _events) = open(cx, state(OPEN, vec![client]), 900.);
    assert!(is_shown(cx, "ai-key-client-0-says") && is_shown(cx, "ai-keys-none"));
    assert!(is_shown(cx, "ai-key-client-0-remove"));
    for other in ["ai-key-client-0-level-1", "ai-key-client-0-pin"] {
        assert!(!is_shown(cx, other), "{other}");
    }
}

/// Without a vault the page says that the list is weaker, and that nobody
/// can connect while there is no client.
#[gpui::test]
fn the_page_says_what_is_missing(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, state(SealState::NoVault, Vec::new()), 900.);
    assert!(is_shown(cx, "ai-keys-none") && is_shown(cx, "ai-keys-no-vault"));
}

#[gpui::test]
fn a_new_client_gets_the_name_and_the_level_that_were_chosen(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx, state(OPEN, Vec::new()), 900.);
    click(cx, "ai-key-add");
    assert!(events.borrow().is_empty(), "no name");
    assert!(is_shown(cx, "ai-key-name-refused"));
    click(cx, "ai-key-name-field");
    cx.simulate_input("laptop");
    click(cx, "ai-key-new-level-3");
    click(cx, "ai-key-add");
    assert!(!is_shown(cx, "ai-key-name-refused"));
    assert_eq!(
        *events.borrow(),
        [AiPageEvent::ClientAdded("laptop".to_owned(), Level::Write)]
    );
}

/// Finding H2: the page had the user paste the key into a terminal. Fails if
/// it is shown before the user asks, if there is a way from the page into the
/// clipboard for it, or if it stays after the user put it away.
#[gpui::test]
fn a_key_is_shown_only_when_asked_for_and_once(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, state(OPEN, vec![listed("laptop")]), 900.);
    let key = ClientKey::make().unwrap();
    let made = MadeClient {
        id: ID.to_owned(),
        name: "laptop".to_owned(),
        key: key.clone(),
        file: Some("/k/a.key".into()),
    };
    page.update(cx, |page, cx| page.show_made(made, cx));
    cx.run_until_parked();
    assert!(is_shown(cx, "ai-key-made") && is_shown(cx, "ai-key-command"));
    assert!(!is_shown(cx, "ai-key"));
    // The button that ends it speaks of no key as long as none is shown.
    let done = page.read_with(cx, |page, _| page.key_done_label());
    assert_eq!(done, mimir_ui::text("ai.key_done", "en"));
    click(cx, "ai-key-command-copy");
    click(cx, "ai-key-show");
    let done = page.read_with(cx, |page, _| page.key_done_label());
    assert_eq!(done, mimir_ui::text("ai.key_hide", "en"));
    assert!(is_shown(cx, "ai-key") && !is_shown(cx, "ai-key-show"));
    assert_eq!(
        *events.borrow(),
        [AiPageEvent::ClientCommandCopied(ID.to_owned())]
    );
    let printed = page.read_with(cx, |page, _| {
        format!("{:?} {:?}", page.state(), page.made())
    });
    assert!(!printed.contains(key.reveal()));

    click(cx, "ai-key-hide");
    assert!(!is_shown(cx, "ai-key") && !is_shown(cx, "ai-key-made"));
    assert!(page.read_with(cx, |page, _| page.made().is_none()));
}

/// While it cannot be said who was removed, the page says so and offers the
/// way out only with the vault open.
#[gpui::test]
fn a_list_in_doubt_is_said_and_confirmed_with_the_vault_open(cx: &mut TestAppContext) {
    for (seals, offered) in [(OPEN, true), (SealState::Locked, false)] {
        let doubtful = AiState {
            clients_in_doubt: true,
            ..state(seals, vec![listed("laptop")])
        };
        let (_page, cx, events) = open(cx, doubtful, 900.);
        assert!(is_shown(cx, "ai-keys-doubt"));
        assert_eq!(is_shown(cx, "ai-keys-checked"), offered);
        if offered {
            click(cx, "ai-keys-checked");
            assert_eq!(*events.borrow(), [AiPageEvent::ClientsChecked]);
        }
    }
}

/// While it cannot be told who was removed no client counts, and every row
/// said "Remove it and make the client anew" although its entry was in order
/// and "List checked" is the way out.
///
/// Fails if a row goes by `counts` alone.
#[gpui::test]
fn a_list_in_doubt_sends_nobody_to_make_the_clients_anew(cx: &mut TestAppContext) {
    for in_doubt in [true, false] {
        let mut client = listed("laptop");
        client.counts = false;
        let said = AiState {
            clients_in_doubt: in_doubt,
            ..state(OPEN, vec![client])
        };
        let (_page, cx, _events) = open(cx, said, 900.);
        assert_eq!(is_shown(cx, "ai-key-client-0-says"), !in_doubt);
        assert_eq!(is_shown(cx, "ai-keys-checked"), in_doubt);
    }
}

/// No text of the program sends the key through a terminal.
#[test]
fn no_text_tells_the_user_to_paste_a_key() {
    for locale in ["de", "en"] {
        let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
        let texts = std::fs::read_to_string(path).unwrap();
        for line in texts.lines().filter(|line| line.starts_with("ai.key")) {
            for word in ["umask", "Ctrl+D", "Strg+D", "cat >", "paste", "füge"] {
                assert!(!line.contains(word), "{line}");
            }
        }
    }
}

#[test]
fn what_holds_for_a_client_is_said_in_words() {
    let mut client = listed("laptop");
    assert_eq!(client_says(&client, false, false), None);
    assert!(client_says(&client, true, false).is_some());
    client.counts = false;
    let without = client_says(&client, false, false).unwrap();
    assert_ne!(Some(without), client_says(&client, true, false));
    // Nothing counts while the list is in doubt: no word about this entry.
    assert_eq!(client_says(&client, false, true), None);

    client.spoke = Some("/usr/bin/claude".to_owned());
    assert!(client_program_text(&client).contains("/usr/bin/claude"));
    // A shell is not offered, and the text says why.
    client.spoke = Some("/usr/bin/bash".to_owned());
    assert!(!client_program_text(&client).contains("/usr/bin/bash"));
    client.program = Some("/opt/agent\u{202e}x".to_owned());
    let pinned = client_program_text(&client);
    assert!(pinned.contains("/opt/agent") && !pinned.contains('\u{202e}'));
}
