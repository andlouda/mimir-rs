//! What somebody who can write the user's files does beside the vault, and
//! what the model knows of it then.

use mimir_core::seal::{BESIDE_KIND, HELD_KIND};
use mimir_core::store::testing::RawStore;
use serde_json::{json, Value};

use crate::world::{World, A, B, DRAFT, DRAFT_NOTE, FORGED, NOTE, WITNESS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harm {
    /// The file says something else, and its note does not.
    Mismatch,
    /// The file goes.
    NoteOnly,
    /// The note goes.
    FileOnly,
    /// The note says something else, and its number is the same.
    NoteEdited,
    /// Both go.
    Removed,
    /// Both are put back as they were before the last write.
    RolledBack,
    /// A note that a vault ended and left nothing.
    PlantedEnd,
    /// The note of the last write into the register goes.
    WitnessGone,
    /// The same note with the highest number there almost is.
    WitnessForged,
    /// The same note with a number that reads, one more than the last write.
    WitnessAhead,
    /// That, and a note that a vault ended with that very write and left
    /// nothing.
    EndForged,
    /// While an end waits for its proof: a draft that fits and says that
    /// nothing was restricted.
    DraftEmptied,
    /// The same, and it says that this is all that this very vault left.
    DraftForged,
    /// The file of the draft goes, and its note stays.
    DraftFileGone,
    /// Both go.
    DraftGone,
    /// The note of the draft is none.
    DraftDamaged,
}

/// All that is done to the draft of an end.
pub const AT_THE_DRAFT: [Harm; 5] = [
    Harm::DraftEmptied,
    Harm::DraftForged,
    Harm::DraftFileGone,
    Harm::DraftGone,
    Harm::DraftDamaged,
];

impl World {
    /// Does this to the draft that is there. `false` if there is none that
    /// speaks of an end, or none that restricts something where that is what
    /// goes.
    pub fn harm_the_draft(&mut self, harm: Harm) -> bool {
        let Some(text) = self.note(DRAFT_NOTE).filter(|text| text.contains(" of=")) else {
            return false;
        };
        let store = &self.windows[A].store;
        let kept = store.raw_get::<Value>(BESIDE_KIND, DRAFT).unwrap();
        let restricts = kept.is_some_and(|entry| entry.value.is_some());
        let number = text.split(' ').next().and_then(|last| last.parse().ok());
        let last: u64 = number.expect("a note begins with its number");
        let of = text.split(' ').find(|word| word.starts_with("of="));
        let remove = |kind: &str, id: &str| {
            let file = self.directory.path().join(kind).join(format!("{id}.json"));
            let _ = std::fs::remove_file(file);
        };
        match harm {
            Harm::DraftEmptied => {
                let _ = store.delete(BESIDE_KIND, DRAFT).unwrap();
                self.plant_note(DRAFT_NOTE, &format!("{} -", last + 1));
            }
            Harm::DraftForged if restricts => {
                let _ = store.delete(BESIDE_KIND, DRAFT).unwrap();
                let of = of.expect("it speaks of an end");
                self.plant_note(DRAFT_NOTE, &format!("{} - {of}", last + 1));
            }
            Harm::DraftFileGone if restricts => remove(BESIDE_KIND, DRAFT),
            Harm::DraftGone => {
                remove(BESIDE_KIND, DRAFT);
                remove(HELD_KIND, DRAFT_NOTE);
            }
            Harm::DraftDamaged => self.plant_note(DRAFT_NOTE, "nonsense"),
            _ => return false,
        }
        self.draft_harmed = Some(harm);
        true
    }

    /// The window that looks first finds that the two files are not what they
    /// were, and says it. If it wrote them it knows what was in them, and
    /// nothing is lost. Whatever is done before that look is found as one.
    fn tampered(&mut self) {
        self.owner.words += usize::from(!self.unseen);
        self.unseen = true;
        if self.writer != Some(self.first) {
            self.owner.all_is_lost();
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
                let before = value.clone();
                value["sessions"] = json!([]);
                value["rebuilt"] = json!(false);
                value.as_object_mut().unwrap().remove("machine");
                store.put(BESIDE_KIND, &id, &value).unwrap();
                value != before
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
            (at_the_draft, ..) if AT_THE_DRAFT.contains(&at_the_draft) => {
                let done = self.harm_the_draft(harm);
                return self.told_harm(harm, done);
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
                self.owner.all_is_lost();
            }
        }
        self.told_harm(harm, done)
    }

    fn told_harm(&mut self, harm: Harm, done: bool) -> bool {
        self.story.push(format!("harm {harm:?}: {done}"));
        done
    }
}
