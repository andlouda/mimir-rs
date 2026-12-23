//! The list of open sessions, kept as single entries, and the geometry of
//! the window, kept apart from it in a file of this device
//! (docs/SPEC.md, "Was Mimir sich über einen Neustart merkt, und wo").
//!
//! Every session the window keeps (on this machine and on hosts) is one
//! entry of kind [`KIND`] in Mimir's store: the profile of its host, the
//! name of its session, whether its pane is isolated and, for a session of
//! this machine, the directory its shell works in (for a restart of the
//! machine, docs/SPEC.md, "Lokale Panes nach einem Neustart des
//! Rechners"). The geometry (the
//! tree of splits, the minimised panes, the sidebar, the window and the
//! agent panel) may differ per device, so it is no entry: it is the file
//! `geometry.json` in the state directory, and its tree names the panes by
//! the ids of their entries.
//!
//! The window speaks of all this as a [`Kept`], with panes named by their
//! sessions, as before. [`load`] and [`save`] translate between the two.
//!
//! The `layout.json` of before is taken over once ([`take_over`]): its
//! entries and the geometry are written first, and only then is the old file
//! renamed to `layout.json.taken-over`. Nothing is deleted.
//!
//! What is read from the disk is data. An entry whose value is not of the
//! form written here, or whose session fails the rules of a session key, is
//! not used. An entry of another device is neither used nor touched: the
//! sessions of this machine are on this device only, and there is no sync
//! yet. No entry holds a secret, a title or anything a pane showed.

use std::collections::hash_map::Entry as MapEntry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mimir_core::seal::Seals;
use mimir_core::store::{Store, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::layout::{self, Kept, Layout, LayoutError, PanelPlace, WindowPlace, PANEL, WINDOW};
use crate::pane_names::SessionKey;
use crate::split::Node;
use crate::theme;

/// The kind of the entries of the list of open sessions.
pub const KIND: &str = mimir_core::seal::SESSION_KIND;
/// The version of the geometry file this program writes and reads. The
/// `layout.json` of before was version 1.
pub const GEOMETRY_VERSION: u32 = 2;
/// What an old file is called once it is taken over: its name and this.
pub const TAKEN_OVER: &str = "taken-over";
/// The key under which the geometry file has the arrangement of the panes.
const ARRANGEMENT: &str = "arrangement";
/// How many numbered names beside a taken-over file are tried before the
/// takeover gives up and leaves the old file where it is.
const MAX_TAKEN_OVER_NAMES: u32 = 1000;

/// One entry of the list, as it is on disk. A field more or less makes the
/// entry one that is not used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenSession {
    /// The id of the SSH profile of the host; `None` for a session on this
    /// machine.
    pub profile: Option<String>,
    /// The name of the tmux session.
    pub session: String,
    /// Whether its pane is isolated, or was when it went.
    pub isolated: bool,
    /// Where the shell of a session on this machine works, as far as it
    /// is known: the path, never anything in it. A session on a host has
    /// none, and an entry written before 22 December 2026 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// The most bytes of a directory that is kept, as the core tells one.
pub const MAX_DIRECTORY_BYTES: usize = 4096;

/// Whether a directory can be one the core told: an absolute path of at
/// most [`MAX_DIRECTORY_BYTES`] without control characters. What is read
/// from the disk is data; any other is not used.
pub fn is_sound_directory(directory: &str) -> bool {
    directory.starts_with('/')
        && directory.len() <= MAX_DIRECTORY_BYTES
        && !directory.chars().any(char::is_control)
}

impl OpenSession {
    /// Whether the entry can be one of Mimir's: the same rules as the key
    /// of a pane's name, and a directory only on this machine and only one
    /// the core could have told.
    fn is_sound(&self) -> bool {
        let directory = match (&self.profile, &self.directory) {
            (_, None) => true,
            (None, Some(directory)) => is_sound_directory(directory),
            (Some(_), Some(_)) => false,
        };
        directory
            && SessionKey {
                profile: self.profile.clone(),
                session: self.session.clone(),
            }
            .is_sound()
    }
}

/// The arrangement of the panes in the geometry file: the panes named by
/// the ids of their entries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Arrangement {
    tree: Option<Node<String>>,
    minimized: Vec<String>,
    sidebar_width: f32,
    sidebar_shown: bool,
}

/// The name of the geometry file.
pub const GEOMETRY_FILE: &str = "geometry.json";

/// Where the geometry file is, from the environment: beside the
/// `layout.json` of before, with the state of programs.
pub fn geometry_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    layout::layout_path(variable).map(|old| old.with_file_name(GEOMETRY_FILE))
}

/// The live, sound entries of this device, with their ids and when they
/// were last changed.
fn own_entries(store: &Store) -> Result<Vec<(String, u64, OpenSession)>, StoreError> {
    let listing = store.list::<OpenSession>(KIND)?;
    Ok(listing
        .live()
        .filter(|entry| entry.device == store.device())
        .filter_map(|entry| {
            let value = entry.value.as_ref().filter(|value| value.is_sound())?;
            Some((entry.id.clone(), entry.modified, value.clone()))
        })
        .collect())
}

/// The geometry file as a JSON object, if it is one of this version: `None`
/// if there is no file or it is of another version. The error says why the
/// file could not be read; it never quotes the file.
fn read_geometry(path: &Path) -> Result<Option<serde_json::Map<String, Value>>, String> {
    let size = match std::fs::metadata(path) {
        Ok(file) => file.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if size > layout::MAX_BYTES {
        return Err(format!("{size} bytes are too many for a geometry"));
    }
    let content = std::fs::read(path).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_slice(&content).map_err(|error| {
        format!(
            "it is not JSON (line {}, column {})",
            error.line(),
            error.column()
        )
    })?;
    if value.get("version").and_then(Value::as_u64) != Some(GEOMETRY_VERSION.into()) {
        return Ok(None);
    }
    match value {
        Value::Object(entries) => Ok(Some(entries)),
        _ => Ok(None),
    }
}

/// Reads what the last run kept: the geometry from its file, the sessions
/// from the store. Without a geometry file, or with one of another version,
/// the window opens as at the first start; isolated sessions in the list
/// are isolated all the same.
///
/// The error says why the arrangement was not used. The place of the window
/// and the agent panel are read all the same where the file can be read at
/// all, as from the file of before. Without a store no session can be
/// named, so there is no arrangement either.
pub fn load(geometry: &Path, store: Option<&Store>) -> (Kept, Option<LayoutError>) {
    let invalid = |reason: String| LayoutError {
        path: geometry.to_owned(),
        reason,
    };
    let mut kept = Kept::default();
    let mut refused = None;
    let mut arrangement = None;
    match read_geometry(geometry) {
        Ok(Some(mut entries)) => {
            kept.window = entries
                .remove(WINDOW)
                .map(|part| WindowPlace::from_value(&part))
                .unwrap_or_default();
            kept.panel = entries
                .remove(PANEL)
                .map(|part| PanelPlace::from_value(&part))
                .unwrap_or_default();
            if let Some(part) = entries.remove(ARRANGEMENT) {
                // The reasons are fixed texts: the messages of the JSON
                // reader quote what they read.
                let read = serde_json::from_value::<Arrangement>(part)
                    .map_err(|_| "the arrangement does not have the form of one")
                    .and_then(|read| {
                        if read.sidebar_width.is_finite() && read.sidebar_width > 0. {
                            Ok(read)
                        } else {
                            Err("the width of the sidebar is no width")
                        }
                    });
                match read {
                    Ok(read) => arrangement = Some(read),
                    Err(reason) => refused = Some(invalid(reason.to_owned())),
                }
            }
        }
        Ok(None) => {}
        Err(reason) => refused = Some(invalid(reason)),
    }
    let Some(store) = store else {
        return (kept, refused);
    };
    let sessions = match own_entries(store) {
        Ok(sessions) => sessions,
        Err(error) => {
            // Without the list no pane can be named; the window and the
            // panel stand all the same.
            let reason = invalid(error.to_string());
            return (kept, refused.or(Some(reason)));
        }
    };
    let by_id: HashMap<&str, &OpenSession> = sessions
        .iter()
        .map(|(id, _, session)| (id.as_str(), session))
        .collect();
    let mut isolated: Vec<String> = sessions
        .iter()
        .filter(|(_, _, session)| session.isolated)
        .map(|(_, _, session)| session.session.clone())
        .collect();
    isolated.sort();
    isolated.dedup();
    // Where the shells of the sessions of this machine worked: of two
    // entries for one session the one changed last counts, as when they
    // are written.
    let mut by_age: Vec<&(String, u64, OpenSession)> = sessions.iter().collect();
    by_age.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    let mut directories = BTreeMap::new();
    for (_, _, session) in by_age {
        match (&session.profile, &session.directory) {
            (None, Some(directory)) => {
                directories.insert(session.session.clone(), directory.clone());
            }
            _ => {
                directories.remove(&session.session);
            }
        }
    }
    let name = |id: &String| {
        by_id
            .get(id.as_str())
            .map(|session| session.session.clone())
    };
    kept.layout = match arrangement {
        Some(arrangement) => Some(Layout {
            version: layout::VERSION,
            tree: arrangement
                .tree
                .as_ref()
                .and_then(|tree| tree.filter_map(&mut |id: &String| name(id))),
            minimized: arrangement.minimized.iter().filter_map(name).collect(),
            isolated,
            sidebar_width: arrangement.sidebar_width,
            sidebar_shown: arrangement.sidebar_shown,
            directories,
        }),
        // An isolated session stays isolated without the geometry: what a
        // client may not see does not hang on the file of one device.
        None if !isolated.is_empty() => Some(Layout {
            version: layout::VERSION,
            tree: None,
            minimized: Vec::new(),
            isolated,
            sidebar_width: theme::SIDEBAR_WIDTH,
            sidebar_shown: true,
            directories,
        }),
        None => None,
    };
    (kept, refused)
}

/// Every session a layout names: in its tree, minimised or isolated.
fn sessions_of(layout: &Layout) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Some(tree) = &layout.tree {
        let _ = tree.filter_map(&mut |name: &String| {
            names.insert(name.clone());
            Some(())
        });
    }
    names.extend(layout.minimized.iter().cloned());
    names.extend(layout.isolated.iter().cloned());
    names
}

/// Writes what is kept: first the list of sessions, entry by entry, then
/// the geometry, which names them by their ids. `hosts` says for a session
/// on a host the id of its profile; a session it does not know keeps the
/// profile its entry has, and is on this machine without one.
///
/// An entry is written only if its content changes. A session of this
/// device that the layout no longer names gets a deletion mark, and so does
/// the older of two entries for the same session. Without an arrangement
/// the list is left as it is and the geometry has none.
///
/// The geometry file is written so that it is either the old one or the new
/// one: into a file beside it first, then over it. It and its directory are
/// the user's alone. If an entry cannot be written, the geometry is not
/// written either: it would name what is not there.
pub fn save(
    kept: &Kept,
    geometry: &Path,
    store: &Store,
    hosts: &HashMap<String, String>,
) -> std::io::Result<()> {
    let mut nothing = |_: &str, _: Option<&OpenSession>, _: Option<&OpenSession>| {};
    write_kept(kept, geometry, store, hosts, &mut nothing)
}

/// Writes what is kept as [`save`] does, and gives every entry it writes or
/// deletes its seal by the rule of `Seals::after_write` (`docs/SPEC.md`,
/// "Siegel über Einträge, die Rechte geben oder etwas verbergen"): a new
/// entry and one whose isolation the window changed get one where the
/// vault is open (or at its next opening in this run), but an entry that
/// carried no valid seal never gets one on the way to "not isolated", and
/// an entry that is written as it was keeps what it had. A deleted entry
/// loses its seal. Nothing here ever writes what the seals make of an
/// entry: only what the window's own arrangement says.
pub fn save_sealed(
    kept: &Kept,
    geometry: &Path,
    store: &Arc<Store>,
    hosts: &HashMap<String, String>,
    seals: &Seals,
) -> std::io::Result<()> {
    let mut seal = |id: &str, before: Option<&OpenSession>, after: Option<&OpenSession>| {
        let value = |session: &OpenSession| serde_json::to_value(session).ok();
        match after {
            // Sealed as written here, never as read back from the store.
            Some(after) => seals.after_write(
                store,
                KIND,
                id,
                before.and_then(value).as_ref(),
                value(after).as_ref(),
                !after.isolated,
                false,
            ),
            None => seals.dropped(KIND, id),
        }
    };
    write_kept(kept, geometry, store, hosts, &mut seal)
}

/// The remembered sessions of this device whose entry says they were not
/// isolated, by their names, with the id of that entry (of two for one
/// session the one [`save`] keeps). A pane the window brings back for one
/// of them reaches AI clients only while that entry carries its seal, or
/// while there is no vault (`mimir_core::access::Gate::hold_pane`).
pub fn not_isolated_entries(store: &Store) -> HashMap<String, String> {
    let Ok(mut own) = own_entries(store) else {
        return HashMap::new();
    };
    own.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
    let mut first: HashMap<String, (String, bool)> = HashMap::new();
    for (id, _, session) in own {
        first
            .entry(session.session.clone())
            .or_insert((id, session.isolated));
    }
    first
        .into_iter()
        .filter(|(_, (_, isolated))| !isolated)
        .map(|(name, (id, _))| (name, id))
        .collect()
}

/// Told of each entry [`write_kept`] writes: its id, what it was, what it
/// is now (`None` where it was deleted).
type Written<'a> = dyn FnMut(&str, Option<&OpenSession>, Option<&OpenSession>) + 'a;

/// What [`save`] does, telling `written` of every entry it writes (its id,
/// what it was, what it is now) and deletes (what it is now: `None`).
fn write_kept(
    kept: &Kept,
    geometry: &Path,
    store: &Store,
    hosts: &HashMap<String, String>,
    written: &mut Written<'_>,
) -> std::io::Result<()> {
    let failed = |error: StoreError| std::io::Error::other(error.to_string());
    let mut whole = serde_json::Map::new();
    whole.insert("version".to_owned(), Value::from(GEOMETRY_VERSION));
    if let Some(layout) = &kept.layout {
        let mut own = own_entries(store).map_err(failed)?;
        // The one changed last counts; on a tie the larger id, so that every
        // run picks the same one.
        own.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
        let mut current: HashMap<String, (String, OpenSession)> = HashMap::new();
        let mut gone = Vec::new();
        for (id, _, session) in own {
            match current.entry(session.session.clone()) {
                MapEntry::Occupied(_) => gone.push(id),
                MapEntry::Vacant(place) => {
                    place.insert((id, session));
                }
            }
        }
        let wanted = sessions_of(layout);
        let mut ids: HashMap<String, String> = HashMap::new();
        for name in &wanted {
            let before = current.remove(name);
            let profile = hosts
                .get(name)
                .cloned()
                .or_else(|| before.as_ref().and_then(|(_, old)| old.profile.clone()));
            // Only a session of this machine has a directory: the one the
            // window knows now, else the one its entry has, as with the
            // profile. A directory that is no sound one is not kept.
            let directory = match &profile {
                Some(_) => None,
                // One the window knows now that is no sound one leaves the
                // entry's as it is.
                None => layout
                    .directories
                    .get(name)
                    .filter(|directory| is_sound_directory(directory))
                    .cloned()
                    .or_else(|| before.as_ref().and_then(|(_, old)| old.directory.clone()))
                    .filter(|directory| is_sound_directory(directory)),
            };
            let value = OpenSession {
                profile,
                session: name.clone(),
                isolated: layout.isolated.contains(name),
                directory,
            };
            // A name no session key can have is not kept; its pane is not
            // in the geometry either.
            if !value.is_sound() {
                continue;
            }
            let id = match before {
                Some((id, old)) if old == value => id,
                Some((id, old)) => {
                    store.put(KIND, &id, &value).map_err(failed)?;
                    written(&id, Some(&old), Some(&value));
                    id
                }
                None => {
                    let id = Store::new_id().map_err(failed)?;
                    store.put(KIND, &id, &value).map_err(failed)?;
                    written(&id, None, Some(&value));
                    id
                }
            };
            ids.insert(name.clone(), id);
        }
        gone.extend(current.into_values().map(|(id, _)| id));
        for id in gone {
            store.delete(KIND, &id).map_err(failed)?;
            written(&id, None, None);
        }
        let id_of = |name: &String| ids.get(name).cloned();
        let arrangement = Arrangement {
            tree: layout
                .tree
                .as_ref()
                .and_then(|tree| tree.filter_map(&mut |name: &String| id_of(name))),
            minimized: layout.minimized.iter().filter_map(id_of).collect(),
            sidebar_width: layout.sidebar_width,
            sidebar_shown: layout.sidebar_shown,
        };
        whole.insert(ARRANGEMENT.to_owned(), serde_json::to_value(arrangement)?);
    }
    if let Some(window) = kept.window.to_value() {
        whole.insert(WINDOW.to_owned(), window);
    }
    if let Some(panel) = kept.panel.to_value() {
        whole.insert(PANEL.to_owned(), panel);
    }
    write_whole(geometry, &Value::Object(whole))
}

/// Writes a file so that it is either the old one or the new one, never
/// half of either, for its owner alone.
fn write_whole(path: &Path, content: &Value) -> std::io::Result<()> {
    let directory = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the path has no directory",
        )
    })?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let mut beside = path.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&beside)?;
        file.write_all(&serde_json::to_vec_pretty(content)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        std::fs::rename(&beside, path)?;
        sync_directory(directory);
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
}

/// Brings the names in a directory to the disk. A file system that cannot
/// do this is no reason to fail a write that has happened.
fn sync_directory(directory: &Path) {
    if let Ok(handle) = std::fs::File::open(directory) {
        let _ = handle.sync_all();
    }
}

/// Where a run keeps what [`Kept`] holds.
#[derive(Clone)]
pub enum KeepAt {
    /// The list of sessions in the store and the geometry in its file.
    Entries {
        geometry: PathBuf,
        store: Arc<Store>,
        /// Which session is on which host, asked anew at every write:
        /// session name to profile id.
        hosts: Hosts,
    },
    /// As `Entries`, and every entry written is sealed with these seals
    /// ([`save_sealed`]): the window of a run with a core.
    Sealed {
        geometry: PathBuf,
        store: Arc<Store>,
        hosts: Hosts,
        seals: Seals,
    },
    /// The `layout.json` of before, as Mimir wrote it until 21 December
    /// 2026: only in a run whose takeover failed, so that nothing is lost
    /// until the next start tries again.
    OldFile(PathBuf),
}

/// Says which session is on which host: session name to profile id.
pub type Hosts = Arc<dyn Fn() -> HashMap<String, String> + Send + Sync>;

impl KeepAt {
    /// Writes what is kept to where it is kept.
    pub fn save(&self, kept: &Kept) -> std::io::Result<()> {
        match self {
            Self::Entries {
                geometry,
                store,
                hosts,
            } => save(kept, geometry, store, &hosts()),
            Self::Sealed {
                geometry,
                store,
                hosts,
                seals,
            } => save_sealed(kept, geometry, store, &hosts(), seals),
            // The file of before is written as before: without directories.
            Self::OldFile(path) => {
                let mut as_before = kept.clone();
                if let Some(layout) = &mut as_before.layout {
                    layout.directories.clear();
                }
                as_before.save(path)
            }
        }
    }
}

/// What came of a takeover of an old file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeOver {
    /// There is no old file, or one of another version, which is left as
    /// it is.
    Nothing,
    /// Everything in the old file is written anew, and the old file has
    /// this name now.
    Done { kept_at: PathBuf },
    /// The old file cannot be read as one, for this reason. It is left
    /// where it is, unchanged; the next start tries again.
    Damaged { reason: String },
    /// Writing failed, for this reason. The old file is where it was; this
    /// run keeps using it, and the next start tries again.
    Failed { reason: String },
}

/// A name beside `old` for it once it is taken over, that no file has yet:
/// `<name>.taken-over`, else `<name>.taken-over.1` and so on.
pub(crate) fn taken_over_name(old: &Path) -> Option<PathBuf> {
    let first = {
        let mut name = old.as_os_str().to_owned();
        name.push(format!(".{TAKEN_OVER}"));
        PathBuf::from(name)
    };
    let free = |path: &Path| {
        std::fs::symlink_metadata(path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    if free(&first) {
        return Some(first);
    }
    (1..MAX_TAKEN_OVER_NAMES).find_map(|number| {
        let mut name = first.as_os_str().to_owned();
        name.push(format!(".{number}"));
        let candidate = PathBuf::from(name);
        free(&candidate).then_some(candidate)
    })
}

/// The files beside `old` that are a taken-over `old`, as [`take_over`] and
/// [`crate::settings_entries::take_over`] name them, in the order of their
/// names. For the settings page: nobody should have to search the disk.
pub fn taken_over_files(old: &Path) -> Vec<PathBuf> {
    let (Some(directory), Some(name)) = (old.parent(), old.file_name()) else {
        return Vec::new();
    };
    let Some(name) = name.to_str() else {
        return Vec::new();
    };
    let first = format!("{name}.{TAKEN_OVER}");
    let Ok(found) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = found
        .filter_map(Result::ok)
        .filter(|item| {
            item.file_name().to_str().is_some_and(|candidate| {
                candidate == first
                    || candidate
                        .strip_prefix(&first)
                        .and_then(|rest| rest.strip_prefix('.'))
                        .is_some_and(|number| {
                            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
                        })
            })
        })
        .map(|item| item.path())
        .collect();
    files.sort();
    files
}

/// Renames a taken-over file to a free name beside it. The last step of a
/// takeover: before it everything is written.
pub(crate) fn put_aside(old: &Path) -> Result<PathBuf, String> {
    let target = taken_over_name(old)
        .ok_or_else(|| "there is no free name beside the old file".to_owned())?;
    std::fs::rename(old, &target).map_err(|error| error.to_string())?;
    if let Some(directory) = old.parent() {
        sync_directory(directory);
    }
    Ok(target)
}

/// Takes over the `layout.json` of before, once: writes its sessions as
/// entries and its geometry into `geometry`, and only then renames it to
/// `layout.json.taken-over`. `hosts` says which session is on which host
/// (session name to profile id); a session it does not name is one of this
/// machine.
///
/// If anything fails, the old file stays where it is and the next start
/// tries again; what was written already is used again (a session keeps the
/// id of its entry). A file that cannot be read as a layout is left as it
/// is and reported; one of another version is left alone.
pub fn take_over(
    old: &Path,
    geometry: &Path,
    store: &Store,
    hosts: &HashMap<String, String>,
) -> TakeOver {
    match std::fs::metadata(old) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return TakeOver::Nothing,
        Err(error) => {
            return TakeOver::Failed {
                reason: error.to_string(),
            }
        }
        Ok(_) => {}
    }
    // That it can be read at all, apart from what it says: a file that
    // cannot be read now may be read at the next start.
    let bytes = match std::fs::read(old) {
        Ok(bytes) => bytes,
        Err(error) => {
            return TakeOver::Failed {
                reason: error.to_string(),
            }
        }
    };
    // A file of another version is not this program's to take over.
    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
        if value.get("version").and_then(Value::as_u64) != Some(layout::VERSION.into()) {
            return TakeOver::Nothing;
        }
    }
    let (kept, refused) = Kept::load(old);
    if let Some(error) = refused {
        return TakeOver::Damaged {
            reason: error.reason,
        };
    }
    if let Err(error) = save(&kept, geometry, store, hosts) {
        return TakeOver::Failed {
            reason: error.to_string(),
        };
    }
    match put_aside(old) {
        Ok(kept_at) => TakeOver::Done { kept_at },
        Err(reason) => TakeOver::Failed { reason },
    }
}
