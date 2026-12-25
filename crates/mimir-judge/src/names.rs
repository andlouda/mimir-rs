//! What the directories of every Mimir are called (`docs/SPEC.md`,
//! "Instanzen"): what the guards have to know of the names that
//! `mimir_core::instance` gives.

/// What the directories of production are called; those of an instance with
/// a name begin with it and a dash.
pub const DIRECTORY: &str = "mimir-rs";

/// Where the runtime directory of a login without one of the system lies
/// (`docs/SPEC.md`, "Start ohne Laufzeitverzeichnis"), and what it is called
/// there. Known here because `mimir-hook` has to find it as the program makes
/// it.
pub const FALLBACK_BASE: &str = "/tmp";

/// The name of that directory for this user.
pub fn fallback_directory(user: u32) -> String {
    format!("{DIRECTORY}-{user}")
}

/// The mode of that directory, exactly: it lies where everybody may write, so
/// one that is anything else was not made by Mimir, or was opened up since.
pub const FALLBACK_MODE: u32 = 0o700;

/// Whether a name is that of a directory of any instance: its entries, its
/// settings, its state, its sockets, its vault or its record. The guards
/// ask this ([`crate::command`]): no instance's directories are open to an
/// agent of another one.
pub fn is_a_directory(name: &str) -> bool {
    name.strip_prefix(DIRECTORY)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

/// Whether a name is that of a directory of any instance on a host.
pub fn is_a_host_directory(name: &str) -> bool {
    name.strip_prefix('.').is_some_and(is_a_directory)
}

/// Whether a name is that of the record of any instance.
pub fn is_a_record(name: &str) -> bool {
    is_a_directory(name) && name.ends_with("-record")
}
