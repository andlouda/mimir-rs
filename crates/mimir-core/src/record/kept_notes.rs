//! What the limits of the record did is kept beside the record, so that a
//! restart does not forget it and the roll of the hook log cannot erase
//! the only trace (review finding AS-9).
//!
//! The budget of an hour can be spent in a second by forged lines; what
//! the agent then does in that hour is counted and not stored. Before
//! this file only the memory of the run knew that an hour was blinded,
//! and what was pushed out stood in the log of hooks alone, which the
//! same party can roll over with its events (finding L4).
//!
//! A file beside the directory of the record, `<record>.limits.json`
//! (beside and not inside, so that nothing that lists, counts, tidies or
//! deletes the record ever meets it), holds what the limits did, of all
//! panes and all runs together ([`super::budget::sum_of`]): how many
//! lines were counted and not stored, how many entries a size pushed out,
//! how many could not be written, and when last. Numbers only; nothing a pane or a host said. Not by
//! pane: the number of a pane starts anew with every run, and a gap of
//! the old pane 1 must not stand at the new pane 1 (review finding
//! AS2-5). The record page shows it as "earlier runs" and names the file.
//!
//! It is a plain file, also beside a sealed record, and nothing vouches
//! for it: whoever can write the user's files can delete or change it.
//! Deleting it loses these counts and never an entry; what was pushed out
//! also stands in the log of hooks (`record_dropped`). It is written whole (0600, by
//! [`crate::whole_file::write`]) when a pane goes over its budget for the
//! first time in an hour, whenever entries are pushed out, once a minute
//! where more was counted since, and at the end; so a flood makes it be
//! written once a minute, not once a line. Where it cannot be written the
//! next entries try again. The counts between two writings live in memory:
//! after a crash some can be missing, so the page says "at least". No host can
//! write to it or make it roll: it has one entry per pane, at most
//! [`super::budget::MAX_PANES`].

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::budget::{Limited, PaneNote};

/// What the name of the file adds to the name of the directory of the
/// record.
pub const LIMITS_ENDING: &str = ".limits.json";
/// The most bytes that are read of it.
const MAX_BYTES: u64 = 1 << 20;

/// Where the notes of a record in `directory` are kept.
pub fn place(directory: &Path) -> PathBuf {
    let mut name = directory.as_os_str().to_owned();
    name.push(LIMITS_ENDING);
    PathBuf::from(name)
}

/// The notes as the text of the file.
pub fn encode(notes: &[Limited]) -> Vec<u8> {
    let panes: Vec<Value> = notes
        .iter()
        .map(|limited| {
            json!({
                "pane": limited.pane,
                "over_budget": limited.note.over_budget,
                "over_budget_at": limited.note.over_budget_at,
                "pushed_out": limited.note.pushed_out,
                "pushed_out_at": limited.note.pushed_out_at,
                "unwritten": limited.note.unwritten,
                "unwritten_at": limited.note.unwritten_at,
            })
        })
        .collect();
    let mut text = json!({"v": 1, "panes": panes}).to_string().into_bytes();
    text.push(b'\n');
    text
}

/// The notes in the text of the file. What is not of its form is left
/// out, entry by entry; a text of another form holds none.
pub fn decode(text: &[u8]) -> Vec<Limited> {
    let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(text) else {
        return Vec::new();
    };
    if fields.get("v").and_then(Value::as_u64) != Some(1) {
        return Vec::new();
    }
    let Some(Value::Array(panes)) = fields.get("panes") else {
        return Vec::new();
    };
    panes
        .iter()
        .take(super::budget::MAX_PANES)
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            let pane = match entry.get("pane")? {
                Value::Null => None,
                number => Some(number.as_u64()?),
            };
            let number = |key: &str| entry.get(key).and_then(Value::as_u64);
            Some(Limited {
                pane,
                note: PaneNote {
                    over_budget: number("over_budget").unwrap_or(0),
                    over_budget_at: number("over_budget_at"),
                    pushed_out: number("pushed_out").unwrap_or(0),
                    pushed_out_at: number("pushed_out_at"),
                    // Not there in the notes of an earlier version.
                    unwritten: number("unwritten").unwrap_or(0),
                    unwritten_at: number("unwritten_at"),
                },
            })
        })
        .collect()
}

/// The notes kept beside the record in `directory`; none if there is no
/// such file, if it is no regular file of this user, or if it cannot be
/// read.
pub fn load(directory: &Path) -> Vec<Limited> {
    let Ok(mut file) = crate::plain_file::open(&place(directory), false) else {
        return Vec::new();
    };
    let mut text = Vec::new();
    if file
        .by_ref()
        .take(MAX_BYTES)
        .read_to_end(&mut text)
        .is_err()
    {
        return Vec::new();
    }
    decode(&text)
}

/// Writes the notes beside the record. False if that failed; what is in
/// memory stays, and the next writing tries again.
pub fn save(directory: &Path, notes: &[Limited]) -> bool {
    crate::whole_file::write(&place(directory), &encode(notes)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fails if `encode` or `decode` drops a field, and if `decode` took a
    // text of another form for notes.
    #[test]
    fn the_notes_come_back_as_they_were_written_and_nothing_else_is_read_as_notes() {
        let notes = vec![
            Limited {
                pane: None,
                note: PaneNote {
                    over_budget: 0,
                    over_budget_at: None,
                    pushed_out: 12,
                    pushed_out_at: Some(1_800_000_000_000),
                    unwritten: 4,
                    unwritten_at: Some(1_800_000_000_500),
                },
            },
            Limited {
                pane: Some(7),
                note: PaneNote {
                    over_budget: 350,
                    over_budget_at: Some(1_800_000_001_000),
                    pushed_out: 0,
                    pushed_out_at: None,
                    unwritten: 0,
                    unwritten_at: None,
                },
            },
        ];
        assert_eq!(decode(&encode(&notes)), notes);
        for other in [
            &b""[..],
            b"not json",
            b"[]",
            br#"{"v":2,"panes":[{"pane":1,"over_budget":5}]}"#,
            br#"{"v":1,"panes":"x"}"#,
        ] {
            assert_eq!(decode(other), Vec::new(), "{other:?}");
        }
        // An entry of another form is left out for itself.
        let mixed =
            br#"{"v":1,"panes":[{"pane":"x"},{"pane":3,"over_budget":2,"over_budget_at":9}]}"#;
        let read = decode(mixed);
        assert_eq!(read.len(), 1);
        assert_eq!((read[0].pane, read[0].note.over_budget), (Some(3), 2));
    }
}
