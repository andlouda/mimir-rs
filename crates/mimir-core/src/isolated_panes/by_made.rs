//! What the entries of one name say, kept by which session they are of
//! (findings N5 and N10 of the review of 27 December 2026).
//!
//! A name can be another session's by now, so every rule about "the same
//! session" asks which entries **could** be of the same one
//! ([`Made::could_be`]): made in the same second, with the same id where both
//! have one; and an entry that does not say it could be of any. Comparing
//! every entry with every other is work that grows with the square of their
//! number, and there can be 20 000. Here each is put in once, and the ones
//! that could be of a session are found in at most three places.

use std::collections::BTreeMap;

use super::pane_records::Made;

/// Something gathered from entries, for each session they could be of.
#[derive(Debug, Default)]
pub(super) struct ByMade<T> {
    /// From every entry.
    all: T,
    /// From those that do not say when their session was made.
    unsaid: T,
    /// From those that say it, by the second.
    second: BTreeMap<u64, T>,
    /// The same by the second and the id, or that the id is missing.
    exact: BTreeMap<(u64, Option<u64>), T>,
}

impl<T: Default> ByMade<T> {
    /// Puts one entry in: `put` adds it to each place it belongs to.
    pub(super) fn add(&mut self, made: Option<Made>, put: impl Fn(&mut T)) {
        put(&mut self.all);
        match made {
            None => put(&mut self.unsaid),
            Some(Made { at, id }) => {
                put(self.second.entry(at).or_default());
                put(self.exact.entry((at, id)).or_default());
            }
        }
    }

    /// What was gathered from the entries that could be of this session:
    /// together exactly those, each in one of the parts.
    pub(super) fn could_be(&self, made: Option<Made>) -> impl Iterator<Item = &T> {
        let parts = match made {
            None => [Some(&self.all), None, None],
            Some(Made { at, id: None }) => [Some(&self.unsaid), self.second.get(&at), None],
            Some(Made { at, id }) => [
                Some(&self.unsaid),
                self.exact.get(&(at, None)),
                self.exact.get(&(at, id)),
            ],
        };
        parts.into_iter().flatten()
    }
}
