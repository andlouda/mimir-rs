//! The settings presets in words (docs/SPEC.md, "Einstellungsvorlagen"):
//! what the core says holds on this machine, how it differs from the chosen
//! preset, and what another one would change. The page "Settings" draws it
//! (`crate::settings_page`), the page "AI" uses the words for a preset that
//! waits to be confirmed.
//!
//! Nothing is decided here. The core reads what holds
//! (`mimir_core::access::Gate::posture`) and compares
//! (`mimir_core::presets::plan`); this module only says it.

use mimir_core::access::{Gate, ListedPreset, OwnStanding, StandingList};
use mimir_core::claude_hooks::{self, FileState};
use mimir_core::presets::plan::{Change, HookEntry, Item, Plan, Posture, Row, Says};
use mimir_core::presets::{BuiltIn, Developer, OwnPreset, Preset, PresetId, Standing};
use mimir_proto::control::{Level, Levels};
use mimir_proto::RecordLevel;
use rust_i18n::t;
use serde_json::Value;

use crate::ai_page::{as_asked, level_name};
use crate::hooks_page::HooksSetup;
use crate::page_layout;
use crate::page_parts::Status;

mod applying;

pub use applying::{
    apply_label, comes_back, consequences, left_out_text, narrowed_text, not_saved_text,
    opened_text, question_lines,
};

/// The presets and what holds, as the core said it at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetsState {
    /// The preset the user chose last. A label: it is compared, never
    /// believed.
    pub chosen: Option<PresetId>,
    pub own: Vec<ListedPreset>,
    pub posture: Posture,
    /// What the user allowed for good: what counts again where a preset has
    /// the approvals count.
    pub comes_back: StandingList,
    /// In how many panes on hosts simple commands run without a question.
    pub unasked_on_hosts: usize,
}

impl PresetsState {
    /// Asks the gate, and reads the settings of Claude Code. Not for the
    /// window's thread.
    pub fn read(gate: &Gate, setup: &HooksSetup) -> Self {
        Self {
            chosen: gate.chosen_preset(),
            own: gate.own_presets(),
            posture: gate.posture(hook_entry(setup)),
            comes_back: gate.standing_list(),
            unasked_on_hosts: gate.unasked_on_hosts(),
        }
    }

    /// What a preset says, if it can be compared: one of Mimir's, or one of
    /// the user's that counts.
    pub fn preset(&self, id: &PresetId) -> Option<Preset> {
        match id {
            PresetId::BuiltIn(built_in) => Some(built_in.preset()),
            PresetId::Own(id) => {
                let listed = self.own.iter().find(|listed| listed.id == *id)?;
                match &listed.standing {
                    OwnStanding::Counts(own) => Some(own.holds),
                    _ => None,
                }
            }
        }
    }

    /// What this preset would change as things stand.
    pub fn plan(&self, id: &PresetId) -> Option<Plan> {
        self.preset(id).map(|preset| preset.plan(&self.posture))
    }

    /// Every preset that can be compared: those of Mimir, then the user's.
    pub fn choices(&self) -> Vec<PresetId> {
        let own = self
            .own
            .iter()
            .filter(|listed| matches!(listed.standing, OwnStanding::Counts(_)))
            .map(|listed| PresetId::Own(listed.id.clone()));
        BuiltIn::ALL
            .into_iter()
            .map(PresetId::BuiltIn)
            .chain(own)
            .collect()
    }

    /// What a preset is called. One of the user's says so, so that none can
    /// pass for one of Mimir's by its name.
    pub fn name(&self, id: &PresetId) -> String {
        match id {
            PresetId::BuiltIn(built_in) => built_in_name(*built_in),
            PresetId::Own(id) => {
                let listed = self.own.iter().find(|listed| listed.id == *id);
                let name = match listed.map(|listed| &listed.standing) {
                    Some(
                        OwnStanding::Counts(own)
                        | OwnStanding::NotTold(own)
                        | OwnStanding::Unconfirmed(own),
                    ) => as_asked(&own.name),
                    Some(OwnStanding::Damaged) | None => as_asked(id),
                };
                format!("{name} ({})", t!("preset.yours"))
            }
        }
    }

    /// Which preset is chosen, and whether what holds is something else.
    pub fn headline(&self) -> String {
        let Some(chosen) = &self.chosen else {
            return t!("preset.none").into_owned();
        };
        let name = self.name(chosen);
        let Some(plan) = self.plan(chosen) else {
            return format!("{name}: {}", t!("preset.not_compared"));
        };
        let deviation = plan.deviation();
        let count = deviation.looser.len() + deviation.stricter.len();
        match count {
            0 => name,
            1 => format!("{name}, {}", t!("preset.differs_one")),
            _ => format!("{name}, {}", t!("preset.differs_many", count = count)),
        }
    }
}

/// Whether the entry of the checking hook in the settings of Claude Code on
/// this machine fits "asks at dangers", read now. Claude Code runs the hooks
/// of both files: one that asks is enough.
pub fn hook_entry(setup: &HooksSetup) -> HookEntry {
    let Some(program) = setup.hook_program.as_deref() else {
        return HookEntry::NotKnown;
    };
    let command = claude_hooks::check_command(program);
    let files: Vec<_> = [&setup.mimir_file, &setup.user_file]
        .into_iter()
        .flatten()
        .map(|path| claude_hooks::load(path))
        .collect();
    // A file that switches its hooks off runs none of them.
    let mut running = files.iter().filter(|file| !file.switched_off());
    if running
        .clone()
        .any(|file| claude_hooks::is_checking_on(&file.hooks, &command))
    {
        HookEntry::Fits
    } else if running.any(|file| claude_hooks::is_checking_on_with_any_bar(&file.hooks, &command)) {
        HookEntry::OnlyBars
    } else if files.is_empty()
        || files
            .iter()
            .any(|file| matches!(file.state, FileState::Invalid(_)))
    {
        HookEntry::NotKnown
    } else {
        HookEntry::NotSetUp
    }
}

/// What a preset that comes with Mimir is called.
pub fn built_in_name(preset: BuiltIn) -> String {
    match preset {
        BuiltIn::Observe => t!("preset.observe"),
        BuiltIn::Production => t!("preset.production"),
        BuiltIn::Everyday => t!("preset.everyday"),
        BuiltIn::OpenDevelopment => t!("preset.open_development"),
    }
    .into_owned()
}

/// What a preset is for, and what it leaves without a question or closed: the
/// sentences that stand above its comparison, never behind "More".
pub fn about(state: &PresetsState, id: &PresetId) -> Vec<String> {
    let said = match id {
        PresetId::BuiltIn(BuiltIn::Observe) => vec![t!("preset.observe_for")],
        PresetId::BuiltIn(BuiltIn::Production) => vec![t!("preset.production_for")],
        PresetId::BuiltIn(BuiltIn::Everyday) => {
            vec![t!("preset.everyday_for"), t!("preset.everyday_unasked")]
        }
        PresetId::BuiltIn(BuiltIn::OpenDevelopment) => vec![t!("preset.open_development_for")],
        PresetId::Own(id) => {
            let listed = state.own.iter().find(|listed| listed.id == *id);
            let note = listed.and_then(|listed| match &listed.standing {
                OwnStanding::Counts(own) if !own.note.is_empty() => Some(as_asked(&own.note)),
                _ => None,
            });
            note.map(Into::into).into_iter().collect()
        }
    };
    said.into_iter()
        .chain([t!("preset.stays_closed")])
        .map(|text| text.into_owned())
        .collect()
}

pub fn item_text(item: Item) -> String {
    match item {
        Item::Level(level) => t!(
            "preset.item_level",
            number = level.number(),
            name = level_name(level)
        ),
        Item::Standing => t!("preset.item_standing"),
        Item::Developer => t!("preset.item_developer"),
        Item::DeveloperSsh => t!("preset.item_developer_ssh"),
        Item::DeveloperEndsAtStart => t!("preset.item_developer_ends"),
        Item::Hook => t!("preset.item_hook"),
        Item::Record => t!("preset.item_record"),
        Item::VaultLock => t!("preset.item_vault_lock"),
    }
    .into_owned()
}

pub fn says_text(says: Says) -> String {
    match says {
        Says::On => t!("preset.says_on"),
        Says::Off => t!("preset.says_off"),
        Says::Counts => t!("preset.says_counts"),
        Says::Held => t!("preset.says_held"),
        Says::AsksAtDangers => t!("preset.says_asks"),
        Says::OnlyBars => t!("preset.says_only_bars"),
        Says::AsksButEntryOnlyBars => t!("preset.says_entry_only_bars"),
        Says::NotSetUp => t!("preset.says_not_set_up"),
        Says::Record(RecordLevel::Off) => t!("preset.says_record_off"),
        Says::Record(RecordLevel::Actions) => t!("preset.says_record_actions"),
        Says::Record(RecordLevel::Prompts) => t!("preset.says_record_prompts"),
        Says::RecordOn => t!("preset.says_record_at_least"),
        Says::Locks(time) => match time.minutes() {
            Some(minutes) => t!("preset.says_locks_after", minutes = minutes),
            None => t!("preset.says_locks_never_by_time"),
        },
        Says::LocksWithin(time) => match time.minutes() {
            Some(minutes) => t!("preset.says_locks_within", minutes = minutes),
            None => t!("preset.says_locks_unbounded"),
        },
        Says::NoVault => t!("preset.says_no_vault"),
        Says::Untouched => t!("preset.says_untouched"),
        Says::NotKnown => t!("preset.says_not_known"),
    }
    .into_owned()
}

/// The lines of a comparison under their headings, in the order they are
/// shown: what opens first. What a click would do and what it would ask stand
/// apart by their headings and their signs, never by a colour alone.
pub fn groups(plan: &Plan) -> Vec<(Change, String, Vec<String>)> {
    let of = |change: Change| -> Vec<&Row> {
        let rows = plan.rows().iter();
        rows.filter(|row| row.change == change).collect()
    };
    let changing = |change: Change| -> Vec<String> {
        of(change)
            .into_iter()
            .map(|row| {
                let from_to = t!(
                    "preset.change_from_to",
                    now = says_text(row.now),
                    wanted = says_text(row.wanted)
                );
                format!("{}: {from_to}", item_text(row.item))
            })
            .collect()
    };
    // The switches of a developer mode that is off have no effect, and applying
    // puts them the way every preset has them. So they are said that way: "stays"
    // beside the switch as it was would be wrong after the click.
    let stays = |row: &Row| match row.item {
        Item::DeveloperSsh | Item::DeveloperEndsAtStart => row.wanted,
        _ => row.now,
    };
    let same = of(Change::Same)
        .into_iter()
        .map(|row| format!("{}: {}", item_text(row.item), says_text(stays(row))))
        .collect();
    let mut groups = vec![
        (
            Change::Opens,
            format!("+ {}", t!("preset.changes_opens")),
            changing(Change::Opens),
        ),
        (
            Change::Stricter,
            format!("\u{2212} {}", t!("preset.changes_stricter")),
            changing(Change::Stricter),
        ),
    ];
    // That nothing opens, or gets stricter, is said. The other two are left
    // out where they are empty.
    let nothing = || vec![t!("preset.changes_nothing").into_owned()];
    for (_, _, lines) in &mut groups {
        if lines.is_empty() {
            *lines = nothing();
        }
    }
    let by_hand = changing(Change::ByHand);
    groups.push((
        Change::ByHand,
        t!("preset.changes_by_hand").into_owned(),
        by_hand,
    ));
    groups.push((Change::Same, t!("preset.changes_same").into_owned(), same));
    groups.retain(|(_, _, lines)| !lines.is_empty());
    groups
}

/// One line of "what holds now".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holding {
    pub name: String,
    pub now: String,
    /// What the chosen preset says instead, where it says something else.
    pub preset: Option<String>,
    /// How the line stands, for its mark ([`status_of`]); `None` where it
    /// has no one state, as the line of the four levels.
    pub status: Option<Status>,
}

/// The mark of a line of what holds, from what the core says holds for the
/// thing the line is named after. On, off and missing are read off that
/// word. To be looked at is the developer mode while it is on: with it whole
/// kinds of actions can be allowed with one switch each instead of command
/// by command, and the window says at its top all the time that it is on
/// (the text `ai.developer_what`). Nothing else is judged here. What cannot
/// be told right now is missing, never guessed.
pub fn status_of(item: Item, now: Says) -> Option<Status> {
    match (item, now) {
        (Item::Developer, Says::On) => Some(Status::Risky),
        (_, Says::On | Says::Counts | Says::RecordOn) => Some(Status::On),
        (_, Says::AsksAtDangers | Says::OnlyBars | Says::AsksButEntryOnlyBars) => Some(Status::On),
        (_, Says::Locks(_) | Says::LocksWithin(_)) => Some(Status::On),
        (_, Says::Record(RecordLevel::Off)) => Some(Status::Off),
        (_, Says::Record(_)) => Some(Status::On),
        (_, Says::Off | Says::Held) => Some(Status::Off),
        (_, Says::NotSetUp | Says::NoVault | Says::NotKnown) => Some(Status::Missing),
        (_, Says::Untouched) => None,
    }
}

/// What holds on this machine in six lines, each with what the chosen preset
/// says where that is something else.
pub fn holding(state: &PresetsState) -> Vec<Holding> {
    let chosen = state.chosen.as_ref().and_then(|id| state.plan(id));
    let compared = chosen.is_some();
    // What holds is the same in every comparison.
    let plan = chosen.unwrap_or_else(|| BuiltIn::Everyday.preset().plan(&state.posture));
    let row = |item: Item| plan.rows().iter().find(|row| row.item == item);
    let differs = |row: &Row| compared && matches!(row.change, Change::Opens | Change::Stricter);
    // `hidden`: these are said only where the preset wants them otherwise.
    let line = |name: String, items: &[Item], hidden: &[Item]| {
        let rows: Vec<&Row> = items.iter().filter_map(|item| row(*item)).collect();
        let shown: Vec<&Row> = (rows.iter().copied())
            .filter(|row| !hidden.contains(&row.item))
            .collect();
        // Of several things in one line all but the first are named.
        let said = |says: fn(&Row) -> Says, rows: &[&Row]| {
            let parts: Vec<String> = rows
                .iter()
                .map(|row| match row.item {
                    item if item == items[0] => says_text(says(row)),
                    item => format!("{}: {}", item_text(item), says_text(says(row))),
                })
                .collect();
            parts.join("; ")
        };
        let differing: Vec<&Row> = rows.iter().copied().filter(|row| differs(row)).collect();
        Holding {
            name,
            now: said(|row| row.now, &shown),
            preset: (!differing.is_empty()).then(|| said(|row| row.wanted, &differing)),
            // The line is named after its first thing, and stands as it does.
            status: row(items[0]).and_then(|row| status_of(row.item, row.now)),
        }
    };

    let levels = Holding {
        name: t!("preset.item_levels").into_owned(),
        now: state
            .posture
            .levels
            .map_or_else(|| says_text(Says::NotKnown), levels_text),
        preset: (Level::ALL.into_iter())
            .filter_map(|level| row(Item::Level(level)))
            .any(differs)
            .then(|| state.chosen.as_ref().and_then(|id| state.preset(id)))
            .flatten()
            .map(|preset| levels_text(preset.levels)),
        // Four switches in one line: no one state.
        status: None,
    };
    // The switches of a mode that is off say nothing.
    let switches = [Item::DeveloperSsh, Item::DeveloperEndsAtStart];
    let is_off = state.posture.developer.is_some_and(|mode| !mode.on);
    let hidden: &[Item] = if is_off { &switches } else { &[] };
    let developer = [Item::Developer, switches[0], switches[1]];
    vec![
        levels,
        line(item_text(Item::Standing), &[Item::Standing], &[]),
        line(item_text(Item::Developer), &developer, hidden),
        line(item_text(Item::Hook), &[Item::Hook], &[]),
        line(item_text(Item::Record), &[Item::Record], &[]),
        line(item_text(Item::VaultLock), &[Item::VaultLock], &[]),
    ]
}

/// Which levels are on, and which are off.
fn levels_text(levels: Levels) -> String {
    let (on, off): (Vec<Level>, Vec<Level>) =
        (Level::ALL.into_iter()).partition(|level| levels.allows(*level));
    let names = |levels: Vec<Level>| levels.into_iter().map(level_name).collect::<Vec<_>>();
    page_layout::standing(&names(on), &names(off))
}

/// Everything a preset of the user's holds, in one line, for the page "AI"
/// where it waits to be confirmed: a yes is to all of it. What the entry says
/// is data; a value that is no preset says so.
pub fn values_in(content: &Value) -> String {
    let Some(own) = OwnPreset::sound_in(content) else {
        return t!("preset.damaged").into_owned();
    };
    let holds = own.holds;
    let on = |on: bool| says_text(if on { Says::On } else { Says::Off });
    let named = |item: Item, says: String| format!("{}: {says}", item_text(item));
    let mut parts = vec![
        format!(
            "{}: {}",
            t!("preset.item_levels"),
            levels_text(holds.levels)
        ),
        named(
            Item::Standing,
            says_text(match holds.standing {
                Standing::Counts => Says::Counts,
                Standing::Held => Says::Held,
            }),
        ),
        named(Item::Developer, on(holds.developer.is_on())),
        named(
            Item::DeveloperSsh,
            on(holds.developer == Developer::WithSsh),
        ),
        named(
            Item::Hook,
            says_text(if holds.hook_asks {
                Says::AsksAtDangers
            } else {
                Says::Untouched
            }),
        ),
        named(
            Item::Record,
            says_text(if holds.record_on {
                Says::RecordOn
            } else {
                Says::Untouched
            }),
        ),
        named(
            Item::VaultLock,
            says_text(Says::LocksWithin(holds.vault_locks_within)),
        ),
    ];
    if !own.note.is_empty() {
        parts.push(as_asked(&own.note));
    }
    parts.join("; ")
}
