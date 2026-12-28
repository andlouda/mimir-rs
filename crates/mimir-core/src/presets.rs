//! Settings presets (`docs/SPEC.md`, "Einstellungsvorlagen"; the owner's
//! decisions of 27 December 2026): a few named postures of this machine, the
//! four that come with Mimir and the user's own.
//!
//! A preset says six things and nothing else ([`Preset`]). It holds no rule,
//! no set, no pane, no host and no secret, so applying one can never bring a
//! grant along: it can only let count again what the user gave before.
//!
//! - [`plan`] compares a preset with what holds ([`plan::Posture`]) and says
//!   for each thing whether it stays, gets stricter or opens.
//! - [`apply`] carries a plan out through the small trait
//!   [`apply::Switches`]: what gets stricter at once, what opens only after
//!   the user's yes for exactly the list they saw.
//!
//! All of it is pure: no disk, no vault, no clock, no window. The register of
//! restrictions ([`crate::limits`]) and the gate ([`crate::access`]) decide
//! what holds; nothing here is asked before a call of an AI client. Which
//! preset was chosen is a label ([`ActiveValue`]) that gives nothing.
//!
//! No tool of the control interface reaches any of this, and there must never
//! be one (`docs/SPEC.md`, "Ausnahmen von der Werkzeugregel").

use mimir_proto::control::Levels;
use mimir_proto::VaultAutoLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::is_profile_id;
use crate::sets::one_line;

pub mod apply;
pub mod plan;

/// The kind of the entries of the user's own presets, one entry each.
pub const PRESET_KIND: &str = "settings_preset";
/// The kind of the entry that says which preset was chosen last.
pub const ACTIVE_KIND: &str = "active_preset";
/// The most presets of their own the user may keep.
pub const MAX_OWN: usize = 16;
/// The most characters of the name and of the note of a preset.
pub const MAX_NAME: usize = 48;
pub const MAX_NOTE: usize = 200;

/// Whether what the user allowed for good counts. The register's own word for
/// it: a preset names what the register holds.
pub use crate::limits::Standing;

/// The developer mode a preset wants. A mode that is off has no switch, so
/// "SSH without the mode" cannot be written. That the mode ends at the next
/// start is no choice of a preset: no preset lets it stay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Developer {
    Off,
    On,
    WithSsh,
}

impl Developer {
    /// Whether the mode is on.
    pub fn is_on(self) -> bool {
        self != Developer::Off
    }
}

/// The posture a preset stands for. The last three are bounds and no values:
/// a preset can ask for the stricter side and has no word for the other one.
/// So none can switch the record off, add the prompts to it, have the
/// checking hook only bar, or keep the vault open for longer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    /// Which levels are on once access is switched on.
    pub levels: Levels,
    pub standing: Standing,
    pub developer: Developer,
    /// The checking hook of this machine asks at dangers; `false`: the
    /// preset leaves it as it is.
    pub hook_asks: bool,
    /// The record of this machine is at least "what was done"; `false`: the
    /// preset leaves it as it is.
    pub record_on: bool,
    /// The vault locks itself after no more than this.
    pub vault_locks_within: VaultAutoLock,
}

/// A preset that comes with Mimir. Part of the program and no entry of the
/// store: nobody can change one from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuiltIn {
    /// An AI reads and does nothing.
    Observe,
    /// An AI may act, and every action asks, whatever was allowed before.
    Production,
    /// It asks, except for what the user allowed already.
    Everyday,
    /// As few questions as Mimir permits, until the next start.
    OpenDevelopment,
}

impl BuiltIn {
    /// Each opens at least what the one before it opens.
    pub const ALL: [BuiltIn; 4] = [
        BuiltIn::Observe,
        BuiltIn::Production,
        BuiltIn::Everyday,
        BuiltIn::OpenDevelopment,
    ];

    /// Its id, in the place of the id of an entry.
    pub fn id(self) -> &'static str {
        match self {
            BuiltIn::Observe => "observe",
            BuiltIn::Production => "production",
            BuiltIn::Everyday => "everyday",
            BuiltIn::OpenDevelopment => "open_development",
        }
    }

    /// The table of `docs/SPEC.md`, "Die vier mitgelieferten Vorlagen".
    pub fn preset(self) -> Preset {
        let levels = |navigate, write, run| Levels {
            read: true,
            navigate,
            write,
            run,
        };
        match self {
            BuiltIn::Observe => Preset {
                levels: levels(false, false, false),
                standing: Standing::Held,
                developer: Developer::Off,
                hook_asks: true,
                record_on: true,
                vault_locks_within: VaultAutoLock::After15Minutes,
            },
            // Level 4 and neither 2 nor 3: it is the one level where every
            // call asks as long as nothing standing covers it.
            BuiltIn::Production => Preset {
                levels: levels(false, false, true),
                ..BuiltIn::Observe.preset()
            },
            BuiltIn::Everyday => Preset {
                levels: levels(true, true, true),
                standing: Standing::Counts,
                vault_locks_within: VaultAutoLock::After30Minutes,
                ..BuiltIn::Production.preset()
            },
            BuiltIn::OpenDevelopment => Preset {
                developer: Developer::WithSsh,
                hook_asks: false,
                ..BuiltIn::Everyday.preset()
            },
        }
    }
}

/// Which preset: one of Mimir's or one of the user's, by the id of its entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PresetId {
    BuiltIn(BuiltIn),
    Own(String),
}

impl PresetId {
    /// The preset a stored word names; `None` for a word that is no id.
    pub fn read(word: &str) -> Option<Self> {
        let built_in = BuiltIn::ALL.into_iter().find(|preset| preset.id() == word);
        built_in
            .map(PresetId::BuiltIn)
            .or_else(|| is_profile_id(word).then(|| PresetId::Own(word.to_owned())))
    }

    pub fn word(&self) -> &str {
        match self {
            PresetId::BuiltIn(preset) => preset.id(),
            PresetId::Own(id) => id,
        }
    }

    /// What the audit log says of it: the id, never the name.
    pub fn named_in_log(&self) -> String {
        format!("preset:{}", self.word())
    }

    /// The preset a text of [`PresetId::named_in_log`] names.
    pub fn read_named(by: &str) -> Option<Self> {
        by.strip_prefix("preset:").and_then(Self::read)
    }

    /// Which preset a new run takes for chosen where the run before left this
    /// one: "Open development" ends with its run, and "Everyday" is what
    /// comes after it. The entry is not rewritten for it: another window may
    /// still run with what it says.
    #[must_use]
    pub fn after_start(self) -> Self {
        match self {
            PresetId::BuiltIn(BuiltIn::OpenDevelopment) => PresetId::BuiltIn(BuiltIn::Everyday),
            other => other,
        }
    }
}

/// What the entry of kind [`ACTIVE_KIND`] holds. A label: whoever plants
/// another one makes the page show a wrong name with every difference beside
/// it, and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveValue {
    preset: String,
    /// The log has it that what this preset opened until the next start ended.
    /// It says nothing else, and is left out until then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ended: bool,
}

impl ActiveValue {
    pub fn of(preset: &PresetId) -> Self {
        Self {
            preset: preset.word().to_owned(),
            ended: false,
        }
    }

    /// The same, with its end in the log.
    pub fn ended(preset: &PresetId) -> Self {
        Self {
            ended: true,
            ..Self::of(preset)
        }
    }

    /// Whether the log still has to hear of its end.
    pub fn end_is_unsaid(value: &Value) -> bool {
        serde_json::from_value::<Self>(value.clone()).is_ok_and(|value| !value.ended)
    }

    /// The preset a stored value names, if it names one.
    pub fn read(value: &Value) -> Option<PresetId> {
        let value: Self = serde_json::from_value(value.clone()).ok()?;
        PresetId::read(&value.preset)
    }
}

/// What an entry of kind [`PRESET_KIND`] holds. No secret. It counts only
/// with its seal, and one that does not read is never applied in part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnPreset {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub holds: Preset,
}

impl OwnPreset {
    /// A preset under this name. `None` for a name that shows nothing.
    pub fn named(name: &str, note: &str, holds: Preset) -> Option<Self> {
        let own = Self {
            name: one_line(name, MAX_NAME),
            note: one_line(note, MAX_NOTE),
            holds,
        };
        own.is_sound().then_some(own)
    }

    /// The preset a stored value says, if it is a sound one: the one question
    /// whoever shows, confirms or applies one asks.
    pub fn sound_in(value: &Value) -> Option<Self> {
        serde_json::from_value::<Self>(value.clone())
            .ok()
            .filter(Self::is_sound)
    }

    fn is_sound(&self) -> bool {
        !self.name.is_empty()
            && self.name == one_line(&self.name, MAX_NAME)
            && self.note == one_line(&self.note, MAX_NOTE)
    }
}
