//! The settings, one entry each (docs/SPEC.md, "Was Mimir sich über einen
//! Neustart merkt, und wo").
//!
//! Every setting is an entry of kind [`KIND`] in Mimir's store: its key and
//! its value, in the same form as in the `settings.json` of before, or
//! `null` for Mimir's default. A start writes an entry with `null` for
//! every setting that has none, so that each one is a file of its own that
//! can be changed by hand. Of two entries for the same setting the one
//! changed last counts. `rendering` belongs to the device (which GPU it
//! has): an entry of another device does not count for it.
//!
//! The `settings.json` of before is taken over once ([`take_over`]): its
//! values are written as entries first, and only then is the file renamed
//! to `settings.json.taken-over`. Nothing is deleted.
//!
//! Secrets are never settings. What is read from the disk is data: a value
//! that is not one a setting can have costs that setting alone, which then
//! has its default.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use mimir_core::store::{Store, StoreError};
use mimir_core::vault_lock::{unsealed_settings, SETTING_KIND};
use mimir_proto::PaneRuntime;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session_list::{put_aside, TakeOver};
use crate::startup::Settings;
use crate::theme::TextSize;
use crate::window_bar::WindowBar;

/// The kind of the entries of the settings.
pub const KIND: &str = SETTING_KIND;
/// The settings there are, by the keys they had in `settings.json`.
pub const KEYS: [&str; 5] = [RENDERING, PERSISTENCE, TEXT_SIZE, PANE_RUNTIME, WINDOW_BAR];
const PANE_RUNTIME: &str = "pane_runtime";
/// Who draws the bar of the window (`crate::window_bar::WindowBar`).
const WINDOW_BAR: &str = "window_bar";
const RENDERING: &str = "rendering";
const PERSISTENCE: &str = "persistence";
const TEXT_SIZE: &str = "text_size";
/// The settings that belong to the device and not to the user.
const OF_THE_DEVICE: [&str; 1] = [RENDERING];

/// One entry, as it is on disk. A field more or less makes the entry one
/// that is not used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingValue {
    key: String,
    /// `null` for Mimir's default.
    value: Value,
}

/// The settings in a store.
#[derive(Debug, Clone)]
pub struct SettingsEntries {
    store: Arc<Store>,
}

/// A setting whose value was not used, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub key: &'static str,
    pub reason: String,
}

impl SettingsEntries {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    /// The entry that counts for each setting that has one: its id and its
    /// value.
    fn current(&self) -> Result<HashMap<&'static str, (String, Value)>, StoreError> {
        let mut found: HashMap<&'static str, (String, u64, Value)> = HashMap::new();
        for entry in unsealed_settings(&self.store)? {
            let Some(key) = KEYS.into_iter().find(|key| *key == entry.key) else {
                continue;
            };
            if OF_THE_DEVICE.contains(&key) && entry.device != self.store.device() {
                continue;
            }
            let newer = found
                .get(key)
                .is_none_or(|(id, modified, _)| (entry.modified, &entry.id) > (*modified, id));
            if newer {
                found.insert(key, (entry.id, entry.modified, entry.value));
            }
        }
        Ok(found
            .into_iter()
            .map(|(key, (id, _, value))| (key, (id, value)))
            .collect())
    }

    /// The settings as the entries say, and the settings whose value was
    /// not used, each with why. A setting without an entry, or with `null`,
    /// has its default.
    pub fn load(&self) -> Result<(Settings, Vec<Refused>), StoreError> {
        let mut settings = Settings::default();
        let mut refused = Vec::new();
        for (key, (_, value)) in self.current()? {
            if value.is_null() {
                continue;
            }
            let mut alone = serde_json::Map::new();
            alone.insert(key.to_owned(), value);
            match serde_json::from_value::<Settings>(Value::Object(alone)) {
                Ok(read) => match key {
                    RENDERING => settings.rendering = read.rendering,
                    PERSISTENCE => settings.persistence = read.persistence,
                    PANE_RUNTIME => settings.pane_runtime = read.pane_runtime,
                    WINDOW_BAR => settings.window_bar = read.window_bar,
                    _ => settings.text_size = read.text_size,
                },
                Err(error) => {
                    // Somebody chose what panes run in, and nobody can tell
                    // what: the stricter one.
                    if key == PANE_RUNTIME {
                        settings.pane_runtime = PaneRuntime::Box;
                    }
                    refused.push(Refused {
                        key,
                        reason: error.to_string(),
                    });
                }
            }
        }
        refused.sort_by_key(|refused| refused.key);
        Ok((settings, refused))
    }

    /// Writes the value of a setting: into its entry, or into a new one if
    /// it has none.
    fn set(&self, key: &'static str, value: Value) -> Result<(), StoreError> {
        let id = match self.current()?.remove(key) {
            Some((id, _)) => id,
            None => Store::new_id()?,
        };
        self.store.put(
            KIND,
            &id,
            &SettingValue {
                key: key.to_owned(),
                value,
            },
        )?;
        Ok(())
    }

    /// Keeps what the user wants new panes to run in.
    pub fn save_pane_runtime(&self, runtime: PaneRuntime) -> Result<(), StoreError> {
        self.set(PANE_RUNTIME, Value::from(runtime.word()))
    }

    /// Keeps the text size the user chose.
    pub fn save_text_size(&self, size: TextSize) -> Result<(), StoreError> {
        self.set(TEXT_SIZE, Value::from(u32::from(size)))
    }

    /// Keeps who the user wants to draw the bar of the window.
    pub fn save_window_bar(&self, choice: WindowBar) -> Result<(), StoreError> {
        self.set(WINDOW_BAR, Value::from(choice.word()))
    }

    /// Writes an entry with `null` for every setting that has none, so that
    /// each is there to be changed by hand.
    pub fn fill_missing(&self) -> Result<(), StoreError> {
        let current = self.current()?;
        for key in KEYS {
            if !current.contains_key(key) {
                self.set(key, Value::Null)?;
            }
        }
        Ok(())
    }
}

/// Takes over the `settings.json` of before, once: writes every setting in
/// it as an entry, and `null` for one it does not have unless that one has
/// an entry already; only then renames it to `settings.json.taken-over`.
///
/// If anything fails, the file stays where it is and the next start tries
/// again; this run then reads the file as before. A file that is not valid
/// settings is left as it is and reported; the next start tries again, so a
/// file the user mends is taken over then.
pub fn take_over(old: &Path, entries: &SettingsEntries) -> TakeOver {
    // Anybody of the user's can put a file back under this name after the
    // takeover: only a regular file of a settings file's size is read.
    let bytes = match crate::layout::read_small(old, "a settings file") {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return TakeOver::Nothing,
        Err(reason) => return TakeOver::Failed { reason },
    };
    // The file is read by the reader of before, which says what is wrong
    // with it in the words of before.
    if let Err(error) = Settings::load(old) {
        return TakeOver::Damaged {
            reason: error.to_string(),
        };
    }
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(&bytes) else {
        return TakeOver::Damaged {
            reason: "the settings are not a JSON object".to_owned(),
        };
    };
    let current = match entries.current() {
        Ok(current) => current,
        Err(error) => {
            return TakeOver::Failed {
                reason: error.to_string(),
            }
        }
    };
    for key in KEYS {
        let written = match object.get(key) {
            Some(value) => entries.set(key, value.clone()),
            None if current.contains_key(key) => Ok(()),
            None => entries.set(key, Value::Null),
        };
        if let Err(error) = written {
            return TakeOver::Failed {
                reason: error.to_string(),
            };
        }
    }
    match put_aside(old) {
        Ok(kept_at) => TakeOver::Done { kept_at },
        Err(reason) => TakeOver::Failed { reason },
    }
}
