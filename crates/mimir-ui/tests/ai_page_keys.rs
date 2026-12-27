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
    }
}

fn state(seals: SealState, clients: Vec<ListedClient>) -> AiState {
    AiState {
        enabled: true,
        socket: Some(PathBuf::from("/run/user/1000/mimir-rs/control.sock")),
        key_command: Some("(umask 077; cat > /k)".to_owned()),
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
        for part in ["ai-key-client-0", "ai-keys-limits", "ai-key-client-0-level-4"] {
            let painted = cx.debug_bounds(part).expect("it is shown");
            assert!(f32::from(painted.right()) <= width, "{part} at {width}");
        }
        assert!(!is_shown(cx, "ai-keys-none"));
        // The level it has is no wish.
        click(cx, "ai-key-client-0-level-2");
        click(cx, "ai-key-client-0-level-3");
        click(cx, "ai-key-client-0-pin");
        click(cx, "ai-key-client-0-remove");
        assert_eq!(
            *events.borrow(),
            [
                AiPageEvent::ClientLevelChosen(ID.to_owned(), Level::Write),
                AiPageEvent::ClientPinned(ID.to_owned(), Some("/usr/bin/claude".to_owned())),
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

/// Fails if the key is part of the state, of an event or of what is printed,
/// or if it stays after the user put it away.
#[gpui::test]
fn a_key_is_shown_once_and_is_no_part_of_the_state(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, state(OPEN, vec![listed("laptop")]), 900.);
    assert!(!is_shown(cx, "ai-key"));
    let key = ClientKey::make().unwrap();
    let made = MadeClient {
        id: ID.to_owned(),
        name: "laptop".to_owned(),
        key: key.clone(),
    };
    page.update(cx, |page, cx| page.show_made(made, cx));
    cx.run_until_parked();
    assert!(is_shown(cx, "ai-key") && is_shown(cx, "ai-key-command"));
    click(cx, "ai-key-copy");
    click(cx, "ai-key-command-copy");
    assert_eq!(
        *events.borrow(),
        [AiPageEvent::ClientKeyCopied, AiPageEvent::KeyCommandCopied]
    );
    let printed = page.read_with(cx, |page, _| format!("{:?} {:?}", page.state(), page.made()));
    assert!(!printed.contains(key.reveal()));

    click(cx, "ai-key-hide");
    assert!(!is_shown(cx, "ai-key"));
    assert!(page.read_with(cx, |page, _| page.made().is_none()));
}

#[test]
fn what_holds_for_a_client_is_said_in_words() {
    let mut client = listed("laptop");
    assert_eq!(client_says(&client, false), None);
    assert!(client_says(&client, true).is_some());
    client.counts = false;
    let without = client_says(&client, false).unwrap();
    assert_ne!(Some(without), client_says(&client, true));

    client.spoke = Some("/usr/bin/claude".to_owned());
    assert!(client_program_text(&client).contains("/usr/bin/claude"));
    client.program = Some("/opt/agent\u{202e}x".to_owned());
    let pinned = client_program_text(&client);
    assert!(pinned.contains("/opt/agent") && !pinned.contains('\u{202e}'));
}
