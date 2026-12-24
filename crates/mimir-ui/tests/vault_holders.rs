//! Whatever in the window holds content of the vault lets go of it at a lock
//! (`docs/SPEC.md`, "Selbstsperre des Tresors"; finding M9 of the third
//! review): it implements `HoldsVaultContent`, stands in the one list
//! (`Workspace::vault_holders`), and one place takes the lock. These tests
//! read the source of the window, so that a new page cannot be forgotten.
//!
//! What they see:
//!
//! - every type that is drawn (`impl Render for`): it is a holder or is
//!   named in [`HOLDS_NOTHING`] with the reason; a new page fails until
//!   somebody has decided;
//! - every file that names a type or a call that carries content of the
//!   vault or something typed for it ([`CARRIES`]): it is the file of a
//!   holder or is named in [`HANDS_ON`] with the reason;
//! - every holder stands in the list, and nothing else takes the lock.
//!
//! What they cannot see: a page of [`HOLDS_NOTHING`] or a holder that
//! begins to keep something of the vault as an ordinary text or number
//! under a name that is not in [`CARRIES`]; whether a holder really empties
//! all it has (`workspace_clients_vault.rs` and `vault_page.rs` show that
//! for what the holders have today); and copies outside the window's own
//! types, such as what a frame has drawn or a clipboard manager has taken.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What is drawn and holds nothing of the vault, and why that is so.
const HOLDS_NOTHING: [(&str, &str); 14] = [
    (
        "AgentPanel",
        "shows the session files of agents, which the vault does not seal",
    ),
    (
        "AiPage",
        "shows rules, patterns and sessions, which lie readable in the store; what the seals \
         say of patterns and isolated sessions the core keeps through a lock on purpose, and \
         the gate is asked anew at every lock",
    ),
    (
        "AuditPage",
        "shows the logs, which are not sealed and hold no secret",
    ),
    ("HooksPage", "shows settings files of Claude Code"),
    ("HoverWords", "shows the words of a tag"),
    (
        "Inbox",
        "shows who waits, from the hooks and session files of agents",
    ),
    ("KnownHostsPage", "shows files of known hosts"),
    ("MarkdownView", "shows what an agent said"),
    ("OverviewPage", "shows the panes and what runs in them"),
    ("SettingsPage", "shows settings and places"),
    ("Sidebar", "shows panes, hosts and folders"),
    (
        "TerminalView",
        "shows a terminal: what a program printed did not come through Mimir's vault",
    ),
    (
        "TextField",
        "belongs to a page, which empties it: a page with a masked field is a holder",
    ),
    (
        "Workspace",
        "holds the holders and the list of them; of the vault itself only its state and names",
    ),
];

/// Words of the source that carry content of the vault, or something typed
/// that goes into it.
const CARRIES: [&str; 6] = [
    "SecretText",
    "VaultProof",
    "RecordEntry",
    "ImportHolds",
    "Response::Record {",
    "set_masked(",
];

/// Files that name such a word and keep nothing of it, and why.
const HANDS_ON: [(&str, &str); 5] = [
    (
        "ssh_page/hops.rs",
        "part of the page SSH: what was typed for a hop that is put away lies in the page's own \
         `hop_secrets`, which the holder empties (tests/ssh_page_hops.rs)",
    ),
    (
        "text_field.rs",
        "is the masked field itself; its page is the holder",
    ),
    (
        "workspace.rs",
        "hands what was typed on to the core, and what an export file holds to the page",
    ),
    (
        "workspace/record.rs",
        "hands the entries to the page; an answer from before a lock is dropped",
    ),
    (
        "workspace/access.rs",
        "hands entries to the gate; an answer from before a lock is refused",
    ),
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// Every Rust file of the window by its path below `src`, without the lines
/// that are comments.
fn files() -> BTreeMap<String, String> {
    let root = source();
    let mut found = BTreeMap::new();
    let mut left = vec![root.clone()];
    while let Some(directory) = left.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let name = path.strip_prefix(&root).unwrap();
                let code: Vec<String> = std::fs::read_to_string(&path)
                    .unwrap()
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .map(str::to_owned)
                    .collect();
                found.insert(name.to_str().unwrap().to_owned(), code.join("\n"));
            }
        }
    }
    assert!(found.len() > 30, "the source is found: {}", found.len());
    found
}

/// The types that implement this trait, each with its file.
fn implementing(files: &BTreeMap<String, String>, name: &str) -> BTreeMap<String, String> {
    let start = format!("impl {name} for ");
    let mut found = BTreeMap::new();
    for (file, code) in files {
        for line in code.lines() {
            if let Some(rest) = line.trim_start().strip_prefix(&start) {
                let of: String = rest
                    .chars()
                    .take_while(|character| character.is_alphanumeric() || *character == '_')
                    .collect();
                found.insert(of, file.clone());
            }
        }
    }
    found
}

/// The holder that is no page: it is made with the workspace.
const CLIPBOARD: &str = "VaultClipboard";

#[test]
fn every_view_lets_go_of_the_vault_at_a_lock_or_says_why_it_holds_nothing() {
    let files = files();
    let views = implementing(&files, "Render");
    let holders = implementing(&files, "HoldsVaultContent");
    let nothing: BTreeSet<&str> = HOLDS_NOTHING.iter().map(|(name, _)| *name).collect();
    for (view, file) in &views {
        let holds = holders.contains_key(view);
        let told = nothing.contains(view.as_str());
        assert!(
            holds || told,
            "{view} ({file}) is new: does it show or hold anything that came out of the vault or \
             is typed to go into it? Then it implements HoldsVaultContent and stands in \
             Workspace::vault_holders. If not, it stands in HOLDS_NOTHING with the reason."
        );
        assert!(!(holds && told), "{view} is in both lists");
    }
    for name in nothing {
        assert!(views.contains_key(name), "{name} is no view any more");
    }
    for holder in holders.keys() {
        assert!(
            views.contains_key(holder) || holder == CLIPBOARD,
            "{holder} is no view: say here where it is made and why it is in the list"
        );
    }
}

#[test]
fn what_carries_content_of_the_vault_is_named_only_by_holders_and_those_that_hand_it_on() {
    let files = files();
    let holders: BTreeSet<String> = implementing(&files, "HoldsVaultContent")
        .into_values()
        .collect();
    for (file, code) in &files {
        let named: Vec<&str> = CARRIES
            .into_iter()
            .filter(|word| code.contains(word))
            .collect();
        let hands_on = HANDS_ON.iter().any(|(name, _)| name == file);
        assert!(
            named.is_empty() || holders.contains(file) || hands_on,
            "{file} names {named:?}: what it keeps of that has to go at a lock of the vault \
             (HoldsVaultContent), or it keeps nothing and stands in HANDS_ON with the reason"
        );
        assert!(
            !named.is_empty() || !hands_on,
            "{file} names nothing of it any more"
        );
    }
    for (file, _) in HANDS_ON {
        assert!(files.contains_key(file), "{file} is gone");
    }
}

#[test]
fn every_holder_stands_in_the_one_list_and_one_place_takes_the_lock() {
    let files = files();
    let list = {
        let code = &files["workspace/record.rs"];
        let from = code.find("fn vault_holders(").expect("the list");
        let rest = &code[from..];
        // The end of a method: its brace stands at the depth of the impl.
        &rest[..rest.find("\n    }").expect("its end")]
    };
    for holder in implementing(&files, "HoldsVaultContent").keys() {
        // A page by `shown::<Page>(…)`, the clipboard by `Entity<…>`.
        assert!(
            list.contains(&format!("<{holder}>")),
            "{holder} is not in Workspace::vault_holders: a lock does not reach it"
        );
    }

    let count =
        |word: &str| -> usize { files.values().map(|code| code.matches(word).count()).sum() };
    assert_eq!(
        count("Event::VaultLocked"),
        1,
        "one place takes the lock, and it goes through the list"
    );
    // Where it is defined, where the event is taken, and where the window
    // hears that the core failed.
    assert_eq!(count("forget_what_the_vault_gave("), 3);
    let failed = files["workspace.rs"]
        .split("Event::CoreFailed {} =>")
        .nth(1)
        .expect("the failure is taken in the workspace");
    let next = failed
        .find("forget_what_the_vault_gave(")
        .expect("a window without a core lets go as at a lock");
    assert!(next < 1_000, "right where the failure is taken");
    let taken = files["workspace.rs"]
        .split("Event::VaultLocked")
        .nth(1)
        .expect("the event is taken in the workspace");
    let next = taken
        .find("forget_what_the_vault_gave(")
        .expect("it goes through the list");
    assert!(next < 2_000, "right where the event is taken");
}
