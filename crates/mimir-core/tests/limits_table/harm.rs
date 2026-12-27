//! What somebody who can write the user's files does beside the vault; done in
//! [`crate::world::World::harm`].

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
}
