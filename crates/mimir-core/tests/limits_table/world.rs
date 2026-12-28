//! Two windows of Mimir over one directory and one vault, each with a lock
//! state of its own, and beside them what the user said. What the model
//! knows it knows from the clicks and from what happened to the files, never
//! from Mimir.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mimir_core::access::{AccessSettings, Gate, PaneSession};
use mimir_core::limits::register::LIMITS_NAME;
use mimir_core::limits::MachineItem;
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
/// What the user takes away and gives back on the machine as a whole: level 4,
/// and that what they allowed for good counts.
pub const ON_MACHINE: [MachineItem; 2] = [MachineItem::Level(Level::Run), MachineItem::Standing];
/// The ids of the register beside the vault and of its note.
const FILE: &str = "11a1750be51de07e11a1750be51de07e";
pub const NOTE: &str = "11a1750be51de07e11a1750be51de07f";
/// The draft for an end, its note, and the one that says which write into the
/// register of the vault was the last.
const DRAFT: &str = "11a1750be51de07e11a1750be51de080";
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

/// What a window read once of the user's choices: the strictest where that was
/// lost or did not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Knew {
    pub levels: [Level; 3],
    /// Which of [`ON_MACHINE`] were taken away.
    pub off: [bool; 2],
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
    /// Which of [`ON_MACHINE`] the user took away last, and did not give back.
    pub off: [bool; 2],
    /// As `lost`, for those.
    pub off_lost: [bool; 2],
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
    /// What the user had chosen when this window last read all of it; `None`
    /// if it never did.
    pub knew: [Option<Knew>; 2],
    /// While the vault is gone or locked: this window was told of a write it
    /// never saw.
    pub doubts: [bool; 2],
    /// Somebody wrote beside the vault that it ended with this write and left
    /// nothing.
    pub forged: Option<u64>,
}

impl Owner {
    /// Nobody knows any more what the user chose anywhere.
    pub fn all_is_lost(&mut self) {
        self.lost = [true; 3];
        self.off_lost = [true; 2];
    }

    /// What a window knows that reads all of it now.
    fn as_read(&self) -> Knew {
        let gone = |lost: bool| lost || self.damaged;
        let mut knew = Knew {
            levels: self.chosen,
            off: self.off,
        };
        for (level, lost) in knew.levels.iter_mut().zip(self.lost) {
            if gone(lost) {
                *level = Level::Read;
            }
        }
        for (off, lost) in knew.off.iter_mut().zip(self.off_lost) {
            *off |= gone(lost);
        }
        knew
    }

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
    /// Somebody put an empty draft in the place of the one of the end that is
    /// about to happen.
    pub draft_emptied: bool,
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
                off: [false; 2],
                off_lost: [false; 2],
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
            draft_emptied: false,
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

    /// Which of [`ON_MACHINE`] are taken away, as this window sees it.
    pub fn off(&self, who: usize) -> [bool; 2] {
        let now = self.windows[who].gate.machine_in_force();
        ON_MACHINE.map(|item| now.is_taken(item))
    }

    /// The user takes one of them away in this window, or gives it back.
    pub fn switch(&mut self, who: usize, at: usize, off: bool) {
        let (register, beside) = (self.register(), self.beside());
        let gate = &self.windows[who].gate;
        let item = [ON_MACHINE[at]];
        // A "no" always holds, and a yes only if Mimir says so.
        let done = if off {
            gate.take_on_machine(&item);
            true
        } else {
            gate.give_on_machine_unticketed(&item, gate.clicked())
        };
        self.story
            .push(format!("switch {who} {item:?} off {off}: {done}"));
        if done {
            self.owner.off[at] = off;
            self.owner.off_lost[at] = false;
        }
        self.wrote(who, &beside);
        if register != self.register() {
            self.written();
        }
    }

    /// Both windows look, as they do before every decision, and once a
    /// minute at what is to be said in the log.
    pub fn look(&mut self) {
        for who in [self.first, 1 - self.first] {
            // Already an answer may write: a draft that is taken over.
            let beside = self.beside();
            let _ = self.levels(who);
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
                self.owner.knew[who] = Some(self.owner.as_read());
            }
        }
        self.unseen = false;
        let ahead = |owner: &Owner| owner.witness.is_some_and(|last| last > owner.writes);
        for who in [A, B] {
            let doubts = self.owner.doubts[who] || ahead(&self.owner);
            let locked = self.has_vault() && !self.is_open(who);
            self.owner.doubts[who] = (self.missing(who) || locked) && doubts;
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

    pub fn wrote(&mut self, who: usize, before: &[Option<Vec<u8>>; 2]) {
        if self.beside() != *before {
            self.writer = Some(who);
            self.older = Some(before.clone());
        }
    }

    pub fn register(&self) -> Option<Vec<u8>> {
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
        let beside = self.beside();
        let place = self.windows[who].place.another_window();
        self.windows[who] = window(place, self.directory.path(), self.marker, self.ended);
        self.owner.current[who] = false;
        self.owner.knew[who] = None;
        if self.writer == Some(who) {
            self.writer = None;
        }
        self.wrote(who, &beside);
    }

    /// The first half of an end, as the core does it: before the proof.
    pub fn begin_end(&mut self, who: usize) {
        self.draft_emptied = false;
        let window = &self.windows[who];
        assert!(window.seals.note_end(&window.store));
        // The draft says of which write it is, and so does the note.
        self.owner.witness = Some(self.owner.last_write(who));
    }

    /// The proof is right. `false` if the vault stays because another window
    /// restricted something meanwhile.
    pub fn finish_end(&mut self, who: usize, knew: bool) -> bool {
        let emptied = std::mem::replace(&mut self.draft_emptied, false);
        let unseen = self.unseen;
        // After a loss that was said the strictest holds beside the vault for
        // all of it: an emptied draft takes nothing away, and is no news.
        let all_lost = self.owner.lost == [true; 3] && self.owner.all_beside();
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
        } else if emptied && !unseen && !all_lost {
            // This window knows what was in it: nothing is lost, and it says
            // that somebody was there. Once with what somebody did beside the
            // vault, if no window looked since.
            self.owner.words += 1;
        }
        true
    }

    /// Whether this window can say what the register of the vault says now. A
    /// locked one goes by what it read, unless it was told of a later write.
    pub fn knows(&self, who: usize) -> bool {
        let told = !self.is_open(who) && self.owner.doubts[who];
        self.owner.current[who] && !self.owner.damaged && !told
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
            self.owner.all_is_lost();
        }
        self.owner.witness = Some(self.owner.last_write(who));
        self.owner.claim = self.owner.witness;
    }

    /// The user said in this window that the vault is gone, and what lies beside
    /// it says that it is all there is. No session may have more than they chose
    /// last, and nothing they took away on the machine may be back (every check
    /// says that). There may be less only where this window `knew` less once
    /// and had not `seen_there` all it knew: then the later click is lost, and
    /// that is said, once for all of them. A forged end that leaves out
    /// something this window knew is said as well, once with it. Anything else
    /// that is stricter is a fault, and found at the end.
    fn judge(&mut self, who: usize, knew: Option<Knew>, forged: bool, seen_there: bool) {
        let (levels, off) = (self.levels(who), self.off(who));
        let owner = &mut self.owner;
        let mut undone = false;
        if let (Some(knew), false) = (knew, seen_there) {
            for (pane, level) in levels.into_iter().enumerate() {
                let less = level < owner.chosen[pane] && knew.levels[pane] <= level;
                if less && !owner.lost[pane] {
                    owner.lost[pane] = true;
                    undone = true;
                }
            }
            for (at, off) in off.into_iter().enumerate() {
                let less = off && !owner.off[at] && knew.off[at];
                if less && !owner.off_lost[at] {
                    owner.off_lost[at] = true;
                    undone = true;
                }
            }
        }
        let nothing = Knew {
            levels: [Level::Run; 3],
            off: [false; 2],
        };
        let left_out = forged && knew.is_some_and(|knew| knew != nothing);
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
            self.owner.all_is_lost();
            self.owner.damaged = false;
            self.owner.forged = None;
            self.written();
        }
    }

    pub fn lose(&mut self) {
        self.owner.all_is_lost();
        self.owner.words += 1;
    }

    /// The file beside the vault of this kind, if it is there and says
    /// something.
    pub fn file(&self, kind: &str) -> Option<PathBuf> {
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

    /// Puts a draft that fits, with a higher number, and says that nothing was
    /// restricted in the place of the one that is there. `false` if there is
    /// none that speaks of an end.
    pub fn empty_the_draft(&mut self) -> bool {
        let Some(text) = self.note(DRAFT_NOTE).filter(|text| text.contains(" of=")) else {
            return false;
        };
        let number = text.split(' ').next().and_then(|last| last.parse().ok());
        let last: u64 = number.expect("a note begins with its number");
        let _ = self.windows[A].store.delete(BESIDE_KIND, DRAFT).unwrap();
        self.plant_note(DRAFT_NOTE, &format!("{} -", last + 1));
        self.draft_emptied = true;
        true
    }

    /// Takes the note of the last write into the register away.
    pub fn take_witness(&self) -> bool {
        let place = self.directory.path().join(HELD_KIND);
        std::fs::remove_file(place.join(format!("{WITNESS}.json"))).is_ok()
    }
}
