//! What the tests about taking rights away share: a gate over a real store
//! and a vault in memory, driven the way the program drives it, and one of
//! everything the user can give.

// Each test program uses its own part of this.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Allows, Carried, Confirmation, DeveloperMode, Executor, Gate, PaneSession,
    PaneSite, Refusal, Reply, UserChange, DEVELOPER_KIND, RULE_KIND, SWITCH_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::seal::{MemorySeals, Reading, Seals};
use mimir_core::sets::{PANE_SETS_KIND, SET_KIND};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels, PaneInfo, Tool};
use serde_json::Value;

pub const SESSION: &str = "pane-1";
pub const MADE: u64 = 1_700_000_000;
/// The id of an entry somebody else put there.
pub const PLANTED: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

pub const DEVELOPER_ON: DeveloperMode = DeveloperMode {
    on: true,
    ssh: true,
    off_at_start: false,
};

/// How the vault stands while the user takes something away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vault {
    Open,
    Locked,
    Absent,
    Ended,
}

pub const EVERY_VAULT: [Vault; 4] = [Vault::Open, Vault::Locked, Vault::Absent, Vault::Ended];

/// A log that takes every entry and keeps its word, and beside it the level.
#[derive(Default)]
pub struct Log {
    pub said: Mutex<Vec<&'static str>>,
    pub lines: Mutex<Vec<(&'static str, Option<u8>)>>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.said.lock().unwrap().push(entry.tool);
        let line = (entry.tool, entry.level);
        self.lines.lock().unwrap().push(line);
        Ok(())
    }
}

/// The window is asked nothing here.
pub struct Window;

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

pub struct Setup {
    pub vault: Vault,
    pub directory: tempfile::TempDir,
    pub store: Arc<Store>,
    pub log: Arc<Log>,
    pub place: Arc<MemorySeals>,
    pub seals: Seals,
}

/// What the user gave before anything is taken away.
pub struct Given {
    pub rule: String,
    pub set: String,
}

impl Setup {
    /// A store, and a vault that is open where there is to be one: the test
    /// locks it once the user has given what is taken away afterwards.
    pub fn new(vault: Vault) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let place = match vault {
            Vault::Open | Vault::Locked => MemorySeals::open(),
            Vault::Absent | Vault::Ended => MemorySeals::not_set_up(),
        };
        let seals = Self::seals_of(vault, &place, &store);
        Self {
            vault,
            directory,
            store,
            log: Arc::default(),
            place,
            seals,
        }
    }

    /// The seals of one run: with nothing in memory of a run before.
    pub fn seals_of(vault: Vault, place: &Arc<MemorySeals>, store: &Arc<Store>) -> Seals {
        let seals = Seals::new(place.clone());
        match vault {
            Vault::Open | Vault::Locked => {}
            Vault::Absent => seals.load_held(store, false),
            Vault::Ended => seals.load_held(store, true),
        }
        seals
    }

    /// A gate as a start of Mimir makes it, with pane 1 back in its session.
    pub fn start(&self) -> Gate {
        let gate = self.start_without_session();
        gate.set_pane_session(
            1,
            PaneSession {
                profile: None,
                session: SESSION.to_owned(),
                created: MADE,
            },
        );
        gate
    }

    /// The same before the window knows which session pane 1 shows.
    pub fn start_without_session(&self) -> Gate {
        let gate = Gate::with_clock(Arc::new(Window), self.log.clone(), || 1_000_000);
        gate.set_settings_unticketed(AccessSettings {
            enabled: true,
            levels: Levels {
                read: true,
                navigate: true,
                write: true,
                run: true,
            },
        });
        gate.use_seals(self.seals.clone());
        gate.use_store(self.store.clone(), self.directory.path().to_owned());
        gate
    }

    /// Mimir ends and starts again: nothing a run kept in memory is left.
    pub fn restart(&mut self) -> Gate {
        self.seals = Self::seals_of(self.vault, &self.place, &self.store);
        self.start()
    }

    /// The whole program ends and starts again: a new store over the same
    /// directory and new seals over the same vault. What only a store or a
    /// gate of the last run remembered is gone.
    pub fn restart_whole(&mut self) -> Gate {
        self.store = Arc::new(Store::open(self.directory.path()).unwrap());
        self.restart_without_session()
    }

    /// A restart, before the window knows which session pane 1 shows.
    pub fn restart_without_session(&mut self) -> Gate {
        self.seals = Self::seals_of(self.vault, &self.place, &self.store);
        self.start_without_session()
    }

    /// The vault locks, where the case is one with a locked vault.
    pub fn lock_if_locked(&self) {
        if self.vault == Vault::Locked {
            self.place.lock();
        }
    }

    /// The user opens the vault again, where it was locked.
    pub fn open_again(&self) {
        if self.vault == Vault::Locked {
            self.place.unlock();
        }
    }

    /// Puts a file there as somebody else would: no seal and no note is
    /// made for it.
    pub fn plant(&self, kind: &str, id: &str, value: &Value) {
        if value.is_object() {
            self.store.put(kind, id, value).unwrap();
            return;
        }
        // Mimir's own store writes no such value: the file as somebody else
        // would leave it, made of one it does write.
        self.store.put(kind, id, &serde_json::json!({})).unwrap();
        let file = self.directory.path().join(kind).join(format!("{id}.json"));
        let whole = std::fs::read(&file).unwrap();
        let mut whole: Value = serde_json::from_slice(&whole).unwrap();
        assert_eq!(whole["value"], serde_json::json!({}));
        whole["value"] = value.clone();
        std::fs::write(&file, whole.to_string()).unwrap();
    }

    /// What an entry says on the disk, if it is there and not deleted.
    pub fn on_disk(&self, kind: &str, id: &str) -> Option<Value> {
        self.store
            .raw_get::<Value>(kind, id)
            .unwrap()
            .and_then(|entry| entry.value)
    }

    /// The ids of the live entries of a kind.
    pub fn live(&self, kind: &str) -> Vec<String> {
        let listing = self.store.raw_list::<Value>(kind).unwrap();
        listing.live().map(|entry| entry.id.clone()).collect()
    }

    /// Every seal the open vault holds over a kind that gives a right.
    pub fn granting_seals(&self) -> BTreeSet<(String, String)> {
        let Reading::Open(opened) = self.seals.reading() else {
            panic!("asked only while the vault is open");
        };
        [
            RULE_KIND,
            DEVELOPER_KIND,
            SWITCH_KIND,
            SET_KIND,
            PANE_SETS_KIND,
        ]
        .into_iter()
        .flat_map(|kind| {
            opened
                .sealed_ids(kind)
                .into_iter()
                .map(move |id| (kind.to_owned(), id))
        })
        .collect()
    }

    pub fn said(&self) -> Vec<&'static str> {
        self.log.said.lock().unwrap().clone()
    }
}

pub fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// Gives one of everything, as the user does in the window: a rule, the
/// developer mode with SSH, simple commands in pane 1, a set with two rules
/// that is on in pane 1, and the level "write" for pane 1.
pub fn give_everything(gate: &Gate) -> Given {
    assert!(gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert!(gate.set_developer_unticketed(DEVELOPER_ON));
    assert!(gate.set_simple_commands_unticketed(1, PaneSite::Local, true));
    let set = gate.add_set(gate.clicked(), "Review").expect("a set");
    assert!(gate.add_set_rule(&set, &words("git diff")));
    assert!(gate.add_set_rule(&set, &words("git status")));
    assert!(gate.set_pane_set_unticketed(1, &set, true));
    assert!(gate.set_pane_level_unticketed(1, Level::Write));
    let rule = gate.rules()[0].id.clone();
    assert!(holds_everything(gate, &set), "given, and it holds");
    Given { rule, set }
}

/// The rules of a set that count right now, by their ids.
pub fn counting_rules(gate: &Gate, set: &str) -> Vec<String> {
    gate.sets()
        .into_iter()
        .filter(|listed| listed.counts && listed.set.id == set)
        .flat_map(|listed| listed.set.set.rules)
        .map(|rule| rule.id)
        .collect()
}

pub fn set_is_on(gate: &Gate, pane: u64, set: &str) -> bool {
    gate.pane_sets()
        .get(&pane)
        .is_some_and(|sets| sets.on.contains(set))
}

pub fn holds_everything(gate: &Gate, set: &str) -> bool {
    gate.rules().len() == 1
        && gate.developer().ssh_free()
        && gate.simple_commands_unasked(1)
        && counting_rules(gate, set).len() == 2
        && set_is_on(gate, 1, set)
        && gate.pane_level(1) == Level::Write
}

/// Everything the user takes away in these tests, one click each.
pub fn takings(given: &Given) -> Vec<UserChange> {
    vec![
        UserChange::RuleRemoved(given.rule.clone()),
        UserChange::SetRuleRemoved {
            set: given.set.clone(),
            rule: "git_diff".to_owned(),
        },
        UserChange::PaneSet {
            pane: 1,
            set: given.set.clone(),
            on: false,
        },
        UserChange::SimpleCommands {
            pane: 1,
            site: PaneSite::Local,
            on: false,
        },
        UserChange::Developer(DeveloperMode::default()),
        UserChange::PaneLevel {
            pane: 1,
            highest: Level::Read,
        },
    ]
}

/// What must be true of a gate once all of [`takings`] were clicked.
pub fn assert_all_taken(gate: &Gate, given: &Given, when: &str) {
    assert!(gate.rules().is_empty(), "{when}: the rule");
    assert!(!gate.developer().on, "{when}: the developer mode");
    assert!(!gate.simple_commands_unasked(1), "{when}: simple commands");
    assert!(
        !counting_rules(gate, &given.set).contains(&"git_diff".to_owned()),
        "{when}: the rule of the set"
    );
    assert!(
        !set_is_on(gate, 1, &given.set),
        "{when}: the set in the pane"
    );
    assert_eq!(gate.pane_level(1), Level::Read, "{when}: the level");
}
