//! Two windows of Mimir over one directory and one vault, each with a lock
//! state of its own, and beside them what the user said. What the model
//! knows it knows from the clicks and from what happened to the files, never
//! from Mimir.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mimir_core::access::{AccessSettings, Gate, PaneSession};
use mimir_core::limits::register::LIMITS_NAME;
use mimir_core::seal::{MemorySeals, SealState, SealVault, Seals, BESIDE_KIND, HELD_KIND};
use mimir_core::secrets::VaultState;
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_core::vault_seen::VaultSeen;
use mimir_proto::control::{Level, Levels};
use serde_json::{json, Value};

use crate::takings::{Log, Window as NoWindow, MADE};

/// The panes both windows show: the user restricts the first two, and never
/// said a word about the third.
pub const PANES: [u64; 3] = [1, 2, 3];
/// The ids of the register beside the vault and of its note.
const FILE: &str = "11a1750be51de07e11a1750be51de07e";
const NOTE: &str = "11a1750be51de07e11a1750be51de07f";
/// The two windows.
pub const A: usize = 0;
pub const B: usize = 1;

pub struct Window {
    pub place: Arc<MemorySeals>,
    pub seals: Seals,
    pub gate: Gate,
    pub store: Arc<Store>,
}

/// What the user said and what became of the files.
#[derive(Debug, Clone)]
pub struct Owner {
    /// The level the user chose last in each pane.
    pub chosen: [Level; 3],
    /// Something was really lost: a session may be stricter than chosen.
    pub lost: bool,
    /// How many words of the log there have to be by now
    /// (`Seals::take_limits_lost`).
    pub words: usize,
    /// Whether what a window read of the register last is the last word said
    /// to it.
    pub current: [bool; 2],
    /// The register in the vault does not read.
    pub damaged: bool,
    /// The register was made while this window could not read it, from what it
    /// knew itself. Whether it still knows everything then is Mimir's to say;
    /// that nothing is wider, and what is lost is said, holds all the same.
    pub vague: [bool; 2],
    /// A vault ended, and since then no word went into a register of another
    /// one: what lies beside the vault is all there is, for every window.
    pub all_beside: bool,
}

pub struct World {
    pub directory: tempfile::TempDir,
    pub windows: [Window; 2],
    pub owner: Owner,
    /// How many words of the log there are.
    pub said: usize,
    /// A marker says that there was a vault here.
    pub marker: bool,
    /// A vault ended here.
    pub ended: bool,
    /// The window that wrote the register beside the vault last, while that
    /// run goes on: it remembers what it wrote.
    pub writer: Option<usize>,
    /// What happened, for the message of a failure.
    pub story: Vec<String>,
    /// Each invariant that was broken, and how at first.
    pub wrong: BTreeMap<&'static str, String>,
}

fn base() -> &'static Path {
    Path::new(env!("CARGO_TARGET_TMPDIR"))
}

fn window(place: Arc<MemorySeals>, directory: &Path, marker: bool, ended: bool) -> Window {
    let store = Arc::new(Store::open(directory).unwrap());
    let seen = VaultSeen::new();
    if marker {
        seen.saw();
    }
    let seals = Seals::with_seen(place.clone(), seen);
    seals.load_held(&store, ended);
    let gate = Gate::with_clock(Arc::new(NoWindow), Arc::new(Log::default()), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.use_seals(seals.clone());
    gate.use_store(store.clone(), directory.to_owned());
    for pane in PANES {
        gate.set_pane_session(
            pane,
            PaneSession {
                profile: None,
                session: format!("pane-{pane}"),
                created: MADE,
            },
        );
    }
    Window {
        place,
        seals,
        gate,
        store,
    }
}

impl World {
    pub fn new(vault: bool) -> Self {
        let directory = tempfile::tempdir_in(base()).unwrap();
        let place = if vault {
            MemorySeals::open()
        } else {
            MemorySeals::not_set_up()
        };
        let other = place.another_window();
        if vault {
            other.unlock();
        }
        let windows = [place, other].map(|place| window(place, directory.path(), vault, false));
        Self {
            directory,
            windows,
            owner: Owner {
                chosen: [Level::Run; 3],
                lost: false,
                words: 0,
                current: [vault; 2],
                damaged: false,
                all_beside: false,
                vague: [false; 2],
            },
            said: 0,
            marker: vault,
            ended: false,
            writer: None,
            story: Vec::new(),
            wrong: BTreeMap::new(),
        }
    }

    pub fn state(&self, who: usize) -> VaultState {
        self.windows[who].place.state()
    }

    pub fn is_open(&self, who: usize) -> bool {
        self.state(who) == VaultState::Unlocked
    }

    fn has_vault(&self) -> bool {
        self.state(A) != VaultState::NotSetUp
    }

    fn missing(&self, who: usize) -> bool {
        self.windows[who].seals.state() == SealState::Gone
    }

    pub fn levels(&self, who: usize) -> [Level; 3] {
        PANES.map(|pane| self.windows[who].gate.pane_level(pane))
    }

    /// Both windows look, as they do before every decision, and once a
    /// minute at what is to be said in the log.
    pub fn look(&mut self) {
        for who in [A, B] {
            let _ = self.levels(who);
            let beside = self.beside();
            self.said += usize::from(self.windows[who].seals.take_limits_lost());
            self.wrote(who, &beside);
        }
        for who in [A, B] {
            if self.is_open(who) {
                self.owner.current[who] = !self.owner.damaged;
                self.owner.vague[who] = false;
            }
        }
    }

    /// Something wrote the register: a window that cannot read it now does
    /// not know what it says.
    fn written(&mut self) {
        for who in [A, B] {
            self.owner.current[who] = self.is_open(who);
            self.owner.vague[who] = false;
        }
        self.owner.all_beside = false;
    }

    /// The files of the register beside the vault, as they are.
    pub fn beside(&self) -> [Option<Vec<u8>>; 2] {
        [BESIDE_KIND, HELD_KIND]
            .map(|kind| self.file(kind).and_then(|path| std::fs::read(path).ok()))
    }

    /// Puts these files there in one step each; one that is `None` goes.
    pub fn put_beside(&self, files: [Option<Vec<u8>>; 2]) {
        for ((kind, id), bytes) in [(BESIDE_KIND, FILE), (HELD_KIND, NOTE)].iter().zip(files) {
            let place = self.directory.path().join(kind);
            let file = place.join(format!("{id}.json"));
            match bytes {
                Some(bytes) => {
                    let new = place.join("new");
                    std::fs::write(&new, bytes).unwrap();
                    std::fs::rename(new, file).unwrap();
                }
                None => drop(std::fs::remove_file(file)),
            }
        }
    }

    /// Takes the entries of the levels away, which say the same once more.
    pub fn wipe_notes(&self) {
        let place = self
            .directory
            .path()
            .join(mimir_core::access::PANE_LEVEL_KIND);
        let _ = std::fs::remove_dir_all(place);
    }

    /// A vault was here, restricted two sessions and ended: both windows go by
    /// what lies beside it.
    pub fn end_of_a_vault(&mut self) {
        self.windows[A].place.unlock();
        self.windows[B].place.unlock();
        self.marker = true;
        self.settle(A);
        self.click(A, 1, Level::Write);
        self.click(A, 2, Level::Write);
        self.look();
        self.end(A);
        self.say_gone(B);
        self.wipe_notes();
        self.look();
        assert_eq!(self.said, 0);
    }

    fn wrote(&mut self, who: usize, before: &[Option<Vec<u8>>; 2]) {
        if self.beside() != *before {
            self.writer = Some(who);
        }
    }

    fn register(&self) -> Option<Vec<u8>> {
        self.windows[A].place.get_raw(LIMITS_NAME)
    }

    pub fn click(&mut self, who: usize, pane: u64, highest: Level) {
        let before = self.windows[who].gate.pane_level(pane);
        let (register, beside) = (self.register(), self.beside());
        let done = self.windows[who]
            .gate
            .set_pane_level_unticketed(pane, highest);
        self.story
            .push(format!("click {who} pane {pane} {highest:?}: {done}"));
        // A "no" always holds, and a yes only if Mimir says so.
        if highest <= before || done {
            self.owner.chosen[pane as usize - 1] = highest;
        }
        self.wrote(who, &beside);
        if register != self.register() {
            self.written();
        }
    }

    pub fn settle(&mut self, who: usize) {
        let (register, beside) = (self.register(), self.beside());
        self.windows[who].gate.settle_seals();
        self.wrote(who, &beside);
        if register != self.register() {
            let knew = self.owner.current;
            self.written();
            for other in [A, B] {
                let made = register.is_none() && knew[other];
                self.owner.vague[other] = made && !self.is_open(other);
            }
        }
    }

    pub fn lock(&mut self, who: usize) {
        self.windows[who].place.lock();
    }

    pub fn open(&mut self, who: usize) {
        if self.has_vault() {
            self.windows[who].place.unlock();
            self.settle(who);
        }
    }

    pub fn restart(&mut self, who: usize) {
        let place = self.windows[who].place.another_window();
        self.windows[who] = window(place, self.directory.path(), self.marker, self.ended);
        self.owner.current[who] = false;
        if self.writer == Some(who) {
            self.writer = None;
        }
    }

    /// The first half of an end, as the core does it: before the proof.
    pub fn begin_end(&mut self, who: usize) {
        let window = &self.windows[who];
        assert!(window.seals.note_end(&window.store));
    }

    /// The proof is right. `false` if the vault stays because another window
    /// restricted something meanwhile.
    pub fn finish_end(&mut self, who: usize, knew: bool) -> bool {
        let beside = self.beside();
        let window = &self.windows[who];
        window.place.lock();
        if !window.seals.limits_end_holds() {
            window.seals.end_not_done();
            return false;
        }
        let before = window.seals.before_end(&window.store).unwrap();
        window.place.remove();
        self.marker = false;
        self.ended = true;
        self.owner.damaged = false;
        self.owner.all_beside = true;
        assert!(window.seals.end_with(&window.store, before));
        window.seals.vault_ended();
        self.wrote(who, &beside);
        if !knew {
            self.lose();
        }
        true
    }

    /// Whether this window can say what the register of the vault says now.
    pub fn knows(&self, who: usize) -> bool {
        self.owner.current[who] && !self.owner.damaged
    }

    /// The user deletes the vault in this window.
    pub fn end(&mut self, who: usize) {
        if self.has_vault() {
            let knew = self.knows(who);
            self.begin_end(who);
            assert!(self.finish_end(who, knew));
        }
    }

    /// The vault goes, and Mimir ends before it could do the rest.
    pub fn end_breaks_off(&mut self, who: usize) {
        if !self.has_vault() {
            return;
        }
        let knew = self.knows(who);
        self.begin_end(who);
        self.windows[who].place.remove();
        self.owner.damaged = false;
        self.owner.all_beside = true;
        // The marker of the vault goes right after it.
        self.marker = false;
        self.ended = true;
        self.restart(who);
        if !knew {
            self.lose();
        }
    }

    /// The user says in this window that the missing vault is gone.
    pub fn say_gone(&mut self, who: usize) {
        if !self.missing(who) {
            return;
        }
        let beside = self.beside();
        let window = &self.windows[who];
        let before = window.seals.before_end(&window.store).unwrap();
        assert!(window.seals.note_end(&window.store));
        assert!(window.seals.end_with(&window.store, before));
        window.seals.vault_ended();
        self.wrote(who, &beside);
        // It ended in the other window: nothing new.
        if std::mem::replace(&mut self.marker, false) {
            self.ended = true;
            self.owner.damaged = false;
            let all_beside = std::mem::replace(&mut self.owner.all_beside, true);
            if self.owner.vague[who] {
                let said = self.said;
                self.look();
                if self.said != said {
                    self.lose();
                }
            } else if !self.owner.current[who] && !all_beside {
                self.lose();
            }
        }
    }

    /// The files of the vault go, and nobody said so.
    pub fn vanish(&mut self) {
        self.windows[A].place.move_away();
    }

    pub fn come_back(&mut self) {
        if self.marker {
            self.windows[A].place.move_back();
        }
    }

    pub fn new_vault(&mut self, who: usize) {
        if self.has_vault() || self.missing(who) || self.marker {
            return;
        }
        self.windows[who].place.unlock();
        self.marker = true;
        self.owner.current = [false; 2];
        // What lies beside goes into the new register, and nothing else. If
        // no vault ever ended here, nothing beside says that it is all.
        let nothing_waits = self.owner.all_beside && self.file(BESIDE_KIND).is_none();
        self.settle(who);
        self.owner.all_beside = nothing_waits;
    }

    pub fn damage_register(&mut self) {
        if self.register().is_some() && self.has_vault() {
            self.windows[A].place.put_raw(LIMITS_NAME, b"nonsense");
            self.owner.damaged = true;
        }
    }

    /// "Siegel neu anlegen" in this window.
    pub fn anew(&mut self, who: usize) {
        if self.is_open(who) && self.windows[who].seals.state() == SealState::Unreadable {
            if !self.owner.damaged {
                let what = format!("window {who} cannot read a register nobody harmed");
                self.wrong.entry("STRICT").or_insert(what);
            }
            assert!(self.windows[who].seals.start_anew());
            self.owner.lost = true;
            self.owner.damaged = false;
            self.written();
        }
    }

    pub fn lose(&mut self) {
        self.owner.lost = true;
        self.owner.words += 1;
    }

    fn file(&self, kind: &str) -> Option<PathBuf> {
        let files = std::fs::read_dir(self.directory.path().join(kind)).ok()?;
        files.flatten().map(|file| file.path()).find(|path| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let entry: Value = serde_json::from_str(&text).unwrap_or_default();
            // Not those of the draft for an end.
            let id = path.file_stem().and_then(|stem| stem.to_str());
            id.is_some_and(|id| [FILE, NOTE].contains(&id)) && entry["value"].is_object()
        })
    }

    /// Somebody changes, or takes away, the register beside the vault or its
    /// note. `false` if there is nothing to harm.
    pub fn harm(&mut self, harm: Harm) -> bool {
        let store = &self.windows[A].store;
        let (file, note) = (self.file(BESIDE_KIND), self.file(HELD_KIND));
        let done = match (harm, file, note) {
            (Harm::NoteOnly, Some(file), _) => std::fs::remove_file(file).is_ok(),
            (Harm::FileOnly, Some(_), Some(note)) => std::fs::remove_file(note).is_ok(),
            (Harm::Mismatch, Some(file), _) => {
                let id = file.file_stem().unwrap().to_str().unwrap().to_owned();
                let kept = store.raw_get::<Value>(BESIDE_KIND, &id).unwrap();
                let mut value = kept.and_then(|entry| entry.value).unwrap();
                value["sessions"] = json!([]);
                value["rebuilt"] = json!(false);
                store.put(BESIDE_KIND, &id, &value).unwrap();
                true
            }
            _ => false,
        };
        if done {
            // The window that looks first says it. If it wrote the file it
            // knows what was in it, and nothing is lost.
            self.owner.words += 1;
            if self.writer != Some(A) {
                self.owner.lost = true;
                // The strictest was written down for all sessions: that a
                // vault nobody looked into goes as well takes no more away.
                self.owner.all_beside = true;
            }
        }
        self.story.push(format!("harm {harm:?}: {done}"));
        done
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harm {
    Mismatch,
    NoteOnly,
    FileOnly,
}
