//! What the note about the register beside the vault says, and how it is
//! written: `<write> <digest>[ unsaid][ of=<write of the register>]`.
//!
//! The digest is of the file and of all the note itself says, so that whoever
//! changes one of the two is found. It has no key: whoever writes both anew is
//! not. Notes from before were a digest of the file alone, or `-` where there
//! is none; they hold until the next write.

use sha2::{Digest, Sha256};

use super::Said;
use crate::limits::writes::write_read;

/// What stands in the place of a digest, or of a number, where there is none.
pub(super) const NONE: &str = "-";
/// The words of a note after the digest.
const UNSAID: &str = "unsaid";
const OF: &str = "of=";

/// The digest of the file alone.
pub(super) fn digest_of(content: Option<&[u8]>) -> String {
    content.map_or_else(
        || NONE.to_owned(),
        |content| super::super::hex(Sha256::digest(content).as_slice()),
    )
}

fn digest_of_both(write: u64, said: &Said, content: Option<&[u8]>) -> String {
    let of = said.of.map_or_else(|| NONE.to_owned(), |of| of.to_string());
    let mut digest = Sha256::new();
    digest.update(format!("{write} {} {of}\n", said.unsaid));
    digest.update(digest_of(content));
    super::super::hex(digest.finalize().as_slice())
}

/// The note as it is written.
pub(super) fn note_of(write: u64, said: &Said, content: Option<&[u8]>) -> String {
    let mut note = format!("{write} {}", digest_of_both(write, said, content));
    if said.unsaid {
        note.push(' ');
        note.push_str(UNSAID);
    }
    if let Some(of) = said.of {
        note.push_str(&format!(" {OF}{of}"));
    }
    note
}

/// The write, the digest, and what else is known; `None` for a note Mimir
/// did not write.
pub(super) fn read_note(text: &str) -> Option<(u64, &str, Said)> {
    let mut words = text.split(' ');
    let write = write_read(words.next()?)?;
    let digest = words.next()?;
    let mut said = Said::default();
    for word in words {
        if word == UNSAID {
            said.unsaid = true;
        } else {
            said.of = Some(write_read(word.strip_prefix(OF)?)?);
        }
    }
    Some((write, digest, said))
}

/// Whether the digest a note gives is the one of what it says and of this
/// file.
pub(super) fn is_digest(noted: &str, write: u64, said: &Said, content: Option<&[u8]>) -> bool {
    noted == digest_of_both(write, said, content) || noted == digest_of(content)
}
