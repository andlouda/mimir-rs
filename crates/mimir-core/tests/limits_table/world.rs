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

pub use crate::harm::Harm;
use crate::takings::{Log, Window as NoWindow, MADE};

/// The panes both windows show: the user restricts the first two, and never
/// said a word about the third.
pub const PANES: [u64; 3] = [1, 2, 3];
/// The ids of the register beside the vault and of its note.
const FILE: &str = "11a1750be51de07e11a1750be51de07e";
pub const NOTE: &str = "11a1750be51de07e11a1750be51de07f";
/// The note of the draft for an end, and the one that says which write into
/// the register of the vault was the last.
pub const DRAFT_NOTE: &str = "11a1750be51de07e11a1750be51de081";
pub const WITNESS: &str = "11a1750be51de07e11a1750be51de082";
/// What somebody writes there who wants Mimir to count on from it: the next
/// write is the last number there is.
pub const FORGED: &str = "18446744073709551614 0";
/// The two windows.
pub const A: usize = 0;
pub const B: usize = 1;

pub struct Window {
    pub place: Arc<MemorySeals>,
    pub seals: Seals,
    pub gate: Gate,
    pub store: Arc<Store>,
}

/// What the user said and what became of the files. The numbers are the
/// model's own: how often something was written, whatever Mimir calls it.
#[derive(Debug, Clone)]
pub struct Owner {
    /// The level the user chose last in each pane.
    pub chosen: [Level; 3],
    /// What was chosen there was really lost, and the user has not chosen
    /// since: this session may be stricter than chosen.
    pub lost: [bool; 3],
    /// How many words of the log there have to be by now
    /// (`Seals::take_limits_lost`).
    pub words: usize,
    /// Whether what a window read of the register last is the last word said
    /// to it.
    pub current: [bool; 2],
    /// The register in the vault does not read.
    pub damaged: bool,
    /// How often the register of a vault was written so far.
    pub writes: u64,
    /// The last of these writes, as the note beside the vault says; `None`
    /// where somebody wrote nonsense into it, 0 where there is none.
    pub witness: Option<u64>,
    /// What lies beside the vault is all that the register restricted up to
    /// this write.
    pub claim: Option<u64>,
    /// While the vault is gone: everything this window knows was seen beside
    /// it, and the clicks since change it there.
    pub handed: [bool; 2],
    /// What the user had chosen when this window last read all of it, level 1
    /// where that was lost or did not read; `None` if it never did.
    pub knew: [Option<[Level; 3]>; 2],
    /// While the vault is gone: this window was told of a write it never saw.
    pub doubts: [bool; 2],
    /// Somebody wrote beside the vault that it ended with this write and left
    /// nothing.
    pub forged: Option<u64>,
}

impl Owner {
    /// A vault ended, and since then no word went into a register of another
    /// one: what lies beside the vault is all there is, for every window.
    fn all_beside(&self) -> bool {
        self.claim.is_some() && self.claim == self.witness
    }

    /// Whether this window can go by its own copy when the vault is gone.
    fn knows_the_last(&self, who: usize) -> bool {
        let last = self.witness.is_some_and(|last| last <= self.writes);
        self.current[who] && last && !self.doubts[who]
    }

    /// The end somebody forged is the one the other note speaks of.
    fn forged_fits(&self) -> bool {
        self.forged.is_some() && self.forged == self.witness
    }

    /// The last write this window knows of when it writes an end down.
    fn last_write(&self, who: usize) -> u64 {
        let noted = self.witness.unwrap_or(0);
        if self.current[who] {
            noted.max(self.writes)
        } else {
            noted
        }
    }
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
    /// The two files beside the vault before they were written last.
    pub older: Option<[Option<Vec<u8>>; 2]>,
    /// The window that looks first from now on: it finds what somebody did.
    pub first: usize,
    /// Somebody harmed the two files, and no window looked since.
    pub unseen: bool,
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
                lost: [false; 3],
                words: 0,
                current: [vault; 2],
                damaged: false,
                writes: 0,
                witness: Some(0),
                claim: None,
                handed: [false; 2],
                knew: [None; 2],
                doubts: [false; 2],
                forged: None,
            },
            said: 0,
            marker: vault,
            ended: false,
            writer: None,
            older: None,
            first: A,
            unseen: false,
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
        for who in [self.first, 1 - self.first] {
            let _ = self.levels(who);
            let beside = self.beside();
            self.said += usize::from(self.windows[who].seals.take_limits_lost());
            self.wrote(who, &beside);
        }
        for who in [A, B] {
            if self.is_open(who) {
                self.owner.current[who] = !self.owner.damaged;
                if !self.owner.damaged && self.register().is_some() {
                    // It reads the last write itself, and notes it.
                    self.owner.witness = Some(self.owner.writes);
                }
                let (owner, mut knew) = (&self.owner, self.owner.chosen);
                for (level, lost) in knew.iter_mut().zip(owner.lost) {
                    if lost || owner.damaged {
                        *level = Level::Read;
                    }
                }
                self.owner.knew[who] = Some(knew);
            }
        }
        self.unseen = false;
        let ahead = |owner: &Owner| owner.witness.is_some_and(|last| last > owner.writes);
        for who in [A, B] {
            let doubts = self.owner.doubts[who] || ahead(&self.owner);
            self.owner.doubts[who] = self.missing(who) && doubts;
            let owner = &self.owner;
            let left = owner.handed[who] || (owner.knows_the_last(who) && owner.all_beside());
            self.owner.handed[who] = self.missing(who) && left;
        }
    }

    /// Something wrote the register: a window that cannot read it now does
    /// not know what it says.
    fn written(&mut self) {
        self.owner.current = [A, B].map(|who| self.is_open(who));
        // Above every number that was noted, as the numbers only grow.
        self.owner.writes = self.owner.last_write(A).max(self.owner.writes) + 1;
        self.owner.witness = Some(self.owner.writes);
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
            self.older = Some(before.clone());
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
            // It is what holds from now on, whatever was lost before.
            self.owner.lost[pane as usize - 1] = false;
        } else {
            // A locked window that knows nothing shows level 1, and does not
            // raise it: `false`. Where that click is less than what was chosen
            // before, it is a "no" to the rest all the same, and has to hold.
            let chosen = &mut self.owner.chosen[pane as usize - 1];
            *chosen = (*chosen).min(highest);
        }
        self.wrote(who, &beside);
        if register != self.register() {
            self.written();
        }
    }

    pub fn settle(&mut self, who: usize) {
        let (register, beside) = (self.register(), self.beside());
        let (waited, none) = (self.file(BESIDE_KIND).is_some(), register.is_none());
        self.windows[who].gate.settle_seals();
        self.wrote(who, &beside);
        // A window that is locked meanwhile does not know what a register says
        // that was made without it.
        if register != self.register() {
            self.written();
        }
        if waited && self.file(BESIDE_KIND).is_none() {
            // Taken in: what lies beside is not all of anything any more.
            self.owner.claim = None;
            self.owner.forged = None;
        }
        if none && self.register().is_some() {
            // The first one of this vault begins far above every number.
            self.owner.forged = None;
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
        self.owner.knew[who] = None;
        if self.writer == Some(who) {
            self.writer = None;
        }
    }

    /// The first half of an end, as the core does it: before the proof.
    pub fn begin_end(&mut self, who: usize) {
        let window = &self.windows[who];
        assert!(window.seals.note_end(&window.store));
        // The draft says of which write it is, and so does the note.
        self.owner.witness = Some(self.owner.last_write(who));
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
        self.owner.claim = self.owner.witness;
        self.owner.forged = None;
        self.owner.knew[who] = None;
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

    /// The vault goes, and Mimir ends before it could do the rest. Then
    /// somebody damages the draft, if `harmed`.
    pub fn end_breaks_off(&mut self, who: usize, harmed: bool) {
        if !self.has_vault() {
            return;
        }
        let knew = self.knows(who);
        self.begin_end(who);
        self.windows[who].place.remove();
        self.owner.damaged = false;
        self.owner.claim = self.owner.witness;
        self.owner.forged = None;
        if harmed {
            self.plant_note(DRAFT_NOTE, "nonsense");
        }
        // The marker of the vault goes right after it.
        self.marker = false;
        self.ended = true;
        self.restart(who);
        if harmed || !knew {
            self.lose();
        }
    }

    /// The user says in this window that the missing vault is gone. What has to
    /// hold then follows from what they chose, and when this window last saw
    /// that; [`World::judge`] says it where something beside the vault says
    /// that it is all there is.
    pub fn say_gone(&mut self, who: usize) {
        if !self.missing(who) {
            return;
        }
        let knows = self.owner.knows_the_last(who);
        let handed = self.owner.handed[who];
        let ended = self.owner.all_beside();
        let forged = self.owner.forged_fits();
        let knew = self.owner.knew[who].take();
        let beside = self.beside();
        let window = &self.windows[who];
        let before = window.seals.before_end(&window.store).unwrap();
        assert!(window.seals.note_end(&window.store));
        assert!(window.seals.end_with(&window.store, before));
        window.seals.vault_ended();
        self.wrote(who, &beside);
        // Otherwise it ended in the other window.
        if std::mem::replace(&mut self.marker, false) {
            self.ended = true;
            self.owner.damaged = false;
        }
        if ended || forged {
            self.judge(who, knew, forged, knows && handed);
            return;
        }
        if !knows {
            self.lose();
        } else if handed {
            // Somebody changed the notes since: what this window knows holds
            // once more, also where the user raised it in the other one.
            self.owner.lost = [true; 3];
        }
        self.owner.witness = Some(self.owner.last_write(who));
        self.owner.claim = self.owner.witness;
    }

    /// The user said in this window that the vault is gone, and what lies beside
    /// it says that it is all there is. No session may have more than they chose
    /// last (every check says that). One may have less only where this window
    /// `knew` less once and had not `seen_there` all it knew: then the later
    /// click is lost, and that is said, once. A forged end that leaves out
    /// something this window knew is said as well, once with it. Anything else
    /// that is stricter is a fault, and found at the end.
    fn judge(&mut self, who: usize, knew: Option<[Level; 3]>, forged: bool, seen_there: bool) {
        let levels = self.levels(who);
        let owner = &mut self.owner;
        let mut undone = false;
        if let (Some(knew), false) = (knew, seen_there) {
            for (pane, level) in levels.into_iter().enumerate() {
                let less = level < owner.chosen[pane] && knew[pane] <= level;
                if less && !owner.lost[pane] {
                    owner.lost[pane] = true;
                    undone = true;
                }
            }
        }
        let left_out = forged && knew.is_some_and(|knew| knew != [Level::Run; 3]);
        owner.words += usize::from(undone || left_out);
        if forged && knew.is_some() {
            // What this window knew is there now.
            owner.forged = None;
            owner.claim = owner.witness;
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
        self.settle(who);
    }

    pub fn damage_register(&mut self) {
        if self.register().is_some() && self.has_vault() {
            self.windows[A].place.put_raw(LIMITS_NAME, b"nonsense");
            self.owner.damaged = true;
            // No window has read what is there now.
            self.owner.current = [false; 2];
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
            self.owner.lost = [true; 3];
            self.owner.damaged = false;
            self.owner.forged = None;
            self.written();
        }
    }

    pub fn lose(&mut self) {
        self.owner.lost = [true; 3];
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

    /// What a note says, if it is there and is one.
    pub fn note(&self, id: &str) -> Option<String> {
        let entry = self.windows[A].store.raw_get::<Value>(HELD_KIND, id);
        let value = entry.ok().flatten()?.value?;
        value["entry"].as_str().map(str::to_owned)
    }

    /// Writes a note as somebody else would.
    pub fn plant_note(&self, id: &str, text: &str) {
        let about = if id == WITNESS {
            "limits_count"
        } else {
            "limits"
        };
        let note = json!({"kind": about, "entry": text});
        self.windows[A].store.put(HELD_KIND, id, &note).unwrap();
    }

    /// Takes the note of the last write into the register away.
    pub fn take_witness(&self) -> bool {
        let place = self.directory.path().join(HELD_KIND);
        std::fs::remove_file(place.join(format!("{WITNESS}.json"))).is_ok()
    }

    /// The window that looks first finds that the two files are not what they
    /// were, and says it. If it wrote them it knows what was in them, and
    /// nothing is lost. Whatever is done before that look is found as one.
    fn tampered(&mut self) {
        self.owner.words += usize::from(!self.unseen);
        self.unseen = true;
        if self.writer != Some(self.first) {
            self.owner.lost = [true; 3];
            // The strictest was written down for all sessions: that a vault
            // nobody looked into goes as well takes no more away. With the
            // vault open the note of the last write is put right before.
            let reads = self.is_open(self.first) && !self.owner.damaged;
            self.owner.claim = Some(if reads && self.register().is_some() {
                self.owner.writes
            } else {
                self.owner.witness.unwrap_or(0)
            });
        }
    }

    /// Notes one write into the register more than there was. `None` if the
    /// note does not read; else what it says now of the levels.
    fn note_one_more(&mut self) -> Option<u64> {
        let noted = self.note(WITNESS)?;
        let (sessions, bars) = noted.split_once(' ')?;
        let sessions = sessions.parse::<u64>().ok()?.checked_add(1)?;
        self.plant_note(WITNESS, &format!("{sessions} {bars}"));
        self.owner.witness = self.owner.witness.map(|last| last + 1);
        Some(sessions)
    }

    /// The number a pair has to have that comes after the one that is there.
    fn next_number(&self) -> u64 {
        let note = self.note(NOTE).unwrap_or_default();
        let last = note.split(' ').next();
        last.and_then(|last| last.parse::<u64>().ok()).unwrap_or(0) + 1
    }

    /// Somebody changes, puts back, plants or takes away what lies beside the
    /// vault. `false` if there is nothing to harm.
    pub fn harm(&mut self, harm: Harm) -> bool {
        let (file, note) = (self.file(BESIDE_KIND), self.file(HELD_KIND));
        let done = match (harm, file, note) {
            (Harm::NoteOnly, Some(file), _) => std::fs::remove_file(file).is_ok(),
            (Harm::FileOnly, Some(_), Some(note)) => std::fs::remove_file(note).is_ok(),
            (Harm::Mismatch, Some(file), _) => {
                let store = &self.windows[A].store;
                let id = file.file_stem().unwrap().to_str().unwrap().to_owned();
                let kept = store.raw_get::<Value>(BESIDE_KIND, &id).unwrap();
                let mut value = kept.and_then(|entry| entry.value).unwrap();
                value["sessions"] = json!([]);
                value["rebuilt"] = json!(false);
                store.put(BESIDE_KIND, &id, &value).unwrap();
                true
            }
            (Harm::NoteEdited, _, Some(_)) => {
                let text = self.note(NOTE).unwrap_or_default();
                let words = text.split(' ').filter(|word| !word.starts_with("of="));
                let kept: Vec<&str> = words.collect();
                let edited = format!("{} of=999999", kept.join(" "));
                let done = edited != text;
                if done {
                    self.plant_note(NOTE, &edited);
                }
                done
            }
            (Harm::Removed, _, Some(_)) => {
                self.put_beside([None, None]);
                true
            }
            (Harm::RolledBack, _, Some(_)) => match self.older.clone() {
                Some(older) if older != self.beside() => {
                    self.put_beside(older);
                    true
                }
                _ => false,
            },
            // Nothing is restricted beside the vault, and somebody says that
            // this is all a vault that ended left.
            (Harm::PlantedEnd, None, _) => {
                let text = format!("{} - of=999999", self.next_number());
                self.plant_note(NOTE, &text);
                self.owner.claim = None;
                self.writer = None;
                return self.told_harm(harm, true);
            }
            // The same with a number the other note vouches for. A window that
            // does not know the last word cannot tell that (`docs/SPEC.md`,
            // "Grenze", 3), so both have to.
            (Harm::EndForged, None, _) => {
                let know = |who| self.knows(who) && self.owner.knew[who].is_some();
                let last = [A, B].into_iter().all(know).then(|| self.note_one_more());
                let Some(last) = last.flatten() else {
                    return self.told_harm(harm, false);
                };
                self.plant_note(NOTE, &format!("{} - of={last}", self.next_number()));
                self.owner.claim = None;
                self.owner.forged = self.owner.witness;
                self.writer = None;
                return self.told_harm(harm, true);
            }
            (Harm::WitnessAhead, ..) => {
                let done = self.note_one_more().is_some();
                return self.told_harm(harm, done);
            }
            (Harm::WitnessGone, ..) => {
                let done = self.take_witness();
                if done {
                    self.owner.witness = Some(0);
                }
                return self.told_harm(harm, done);
            }
            (Harm::WitnessForged, ..) => {
                let done = self.note(WITNESS).is_some();
                if done {
                    self.plant_note(WITNESS, FORGED);
                    self.owner.witness = None;
                }
                return self.told_harm(harm, done);
            }
            _ => false,
        };
        if done {
            self.tampered();
            if harm == Harm::RolledBack {
                // What the older pair says as well may hold on.
                self.owner.lost = [true; 3];
            }
        }
        self.told_harm(harm, done)
    }

    fn told_harm(&mut self, harm: Harm, done: bool) -> bool {
        self.story.push(format!("harm {harm:?}: {done}"));
        done
    }
}
