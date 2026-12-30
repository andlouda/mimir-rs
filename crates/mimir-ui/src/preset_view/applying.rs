//! Applying a settings preset in words (docs/SPEC.md, "Anwenden"): what the
//! click does and what it asks first, the list the one yes is about, and what
//! came of it. The gate decides all of it (`mimir_core::access`); this only
//! says it.

use mimir_core::access::{
    Allows, Approval, NotSaved, PanePermission, PresetNarrowed, PresetNext, PresetOpened,
    PresetShown, StandingList, Void, Widening,
};
use mimir_core::presets::apply::Taken;
use mimir_core::presets::plan::{Gives, Item, LeftOut, Narrowing, Opening, Plan};
use mimir_core::presets::{PresetId, MAX_OWN};
use rust_i18n::t;

use super::{item_text, PresetsState};
use crate::ai_page::{as_asked, rule_text};
use crate::void_texts;

impl PresetsState {
    /// What the page shows of this preset right now, for the click on "Apply":
    /// the gate opens nothing beyond it.
    pub fn shown(&self, id: &PresetId) -> Option<PresetShown> {
        Some(PresetShown {
            id: id.clone(),
            preset: self.preset(id)?,
            plan: self.plan(id)?,
            comes_back: self.comes_back.clone(),
            hook_entry: self.posture.hook_entry,
        })
    }

    /// What of the chosen preset waits for the user's yes, if anything does.
    pub fn waits(&self) -> Option<String> {
        let plan = self.chosen.as_ref().and_then(|id| self.plan(id))?;
        match plan.opens().len() {
            0 => None,
            1 => Some(t!("preset.waits_one").into_owned()),
            count => Some(t!("preset.waits_many", count = count).into_owned()),
        }
    }

    /// The words on the button that leads back to the chosen preset, where
    /// something else holds.
    pub fn back_label(&self) -> Option<String> {
        let plan = self.chosen.as_ref().and_then(|id| self.plan(id))?;
        let deviation = plan.deviation();
        if !deviation.looser.is_empty() {
            Some(t!("preset.back_to_preset").into_owned())
        } else if !deviation.stricter.is_empty() {
            Some(t!("preset.put_in_force").into_owned())
        } else {
            None
        }
    }
}

/// The words on the button that applies a preset: how much of it asks first.
pub fn apply_label(plan: &Plan) -> String {
    match plan.opens().len() {
        0 => t!("preset.apply_at_once"),
        _ if plan.gives() != Gives::Possible => t!("preset.apply_stricter_only"),
        1 => t!("preset.apply_asks_one"),
        count => t!("preset.apply_asks_many", count = count),
    }
    .into_owned()
}

/// What comes with applying it beside the lines of the comparison, said before
/// the click: what counts again, one by one, and what ends for good.
pub fn consequences(state: &PresetsState, plan: &Plan) -> Vec<String> {
    let mut said = Vec::new();
    if !plan.opens().is_empty() {
        match plan.gives() {
            Gives::Possible => {}
            Gives::VaultLocked => said.push(t!("preset.opens_need_vault").into_owned()),
            Gives::Unreadable => said.push(t!("preset.opens_unreadable").into_owned()),
        }
    }
    if plan.opens().contains(&Opening::StandingCounts) {
        said.extend(comes_back(&state.comes_back));
    }
    if plan.opens().contains(&Opening::DeveloperOn) {
        said.push(t!("preset.confirm_until_start").into_owned());
    }
    let ends_ssh = [Narrowing::DeveloperOff, Narrowing::DeveloperSshOff];
    if state.unasked_on_hosts > 0 && ends_ssh.iter().any(|what| plan.takes().contains(what)) {
        said.push(t!("preset.pane_switches_end", count = state.unasked_on_hosts).into_owned());
    }
    said
}

/// Which approvals count again: how many, then each by itself.
pub fn comes_back(list: &StandingList) -> Vec<String> {
    let (rules, sets, panes) = list.counts();
    let mut said = vec![t!(
        "preset.approvals_come_back",
        rules = rules,
        sets = sets,
        panes = panes
    )
    .into_owned()];
    // Every one of them, however many: the yes is to all of them.
    let all = list.all().iter();
    said.extend(all.map(|approval| format!("\u{b7} {}", approval_text(approval, list))));
    said
}

/// What a set of the list is called, by its id; the id where it is not on it.
fn set_called(id: &str, list: &StandingList) -> String {
    let set = list.all().iter().find_map(|approval| match approval {
        Approval::Set(set) if set.id == id => Some(set),
        _ => None,
    });
    match set {
        Some(set) if set.is_built_in() => t!("ai.set_review").into_owned(),
        Some(set) => as_asked(&set.set.name),
        None => as_asked(id),
    }
}

/// One approval. Its texts came from files or were typed: data.
fn approval_text(approval: &Approval, list: &StandingList) -> String {
    let place = |host: &Option<String>, session: &str| match host {
        Some(host) => t!(
            "preset.approval_place_host",
            session = as_asked(session),
            host = as_asked(host)
        ),
        None => t!("preset.approval_place_here", session = as_asked(session)),
    };
    let named = |sets: &[String]| {
        let names = sets.iter().map(|set| set_called(set, list));
        names.collect::<Vec<_>>().join(", ")
    };
    match approval {
        Approval::Rule(Allows::Tool(tool)) => {
            t!("preset.approval_tool", tool = as_asked(tool))
        }
        Approval::Rule(Allows::Host(host)) => {
            t!("preset.approval_host", host = as_asked(host))
        }
        Approval::Rule(Allows::Command(words)) => {
            t!(
                "preset.approval_command",
                words = as_asked(&words.join(" "))
            )
        }
        Approval::Set(set) => {
            let rules: Vec<String> = set.set.rules.iter().map(rule_text).collect();
            t!(
                "preset.approval_set",
                name = set_called(&set.id, list),
                rules = rules.join(", ")
            )
        }
        Approval::SetsOfHost { host, sets } => t!(
            "preset.approval_sets_of_host",
            host = as_asked(host),
            sets = named(sets)
        ),
        Approval::SetsInSession {
            host,
            session,
            sets,
        } => t!(
            "preset.approval_sets_on",
            place = place(host, session),
            sets = named(sets)
        ),
        Approval::SetsInPane { pane, sets } => t!(
            "preset.approval_sets_on",
            place = t!("preset.approval_place_pane", pane = *pane),
            sets = named(sets)
        ),
        Approval::UnaskedInSession { host, session } => {
            t!("preset.approval_unasked", place = place(host, session))
        }
        Approval::UnaskedInPane(pane) => t!(
            "preset.approval_unasked",
            place = t!("preset.approval_place_pane", pane = *pane)
        ),
        Approval::InPane { pane, permission } => {
            let what = match permission {
                PanePermission::Tool(what) | PanePermission::Key(what) => what.clone(),
                PanePermission::Command(words) => words.join(" "),
            };
            t!(
                "preset.approval_in_pane",
                pane = *pane,
                what = as_asked(&what)
            )
        }
    }
    .into_owned()
}

/// The lines of the question, one for each opening. The approvals name what
/// comes back below their line.
pub fn question_lines(widenings: &[Widening]) -> Vec<String> {
    let mut lines = Vec::new();
    for what in widenings {
        let item = match what {
            Widening::LevelOn(level) => Item::Level(*level),
            Widening::DeveloperOn => Item::Developer,
            Widening::DeveloperSshOn => Item::DeveloperSsh,
            Widening::StandingCounts(_) => Item::Standing,
            // A preset opens nothing else. Said as it is called, so that no
            // line can be missing.
            other => {
                lines.push(other.word().to_owned());
                continue;
            }
        };
        match what {
            Widening::StandingCounts(list) => {
                lines.push(format!(
                    "+ {}: {}",
                    item_text(item),
                    t!("preset.says_counts")
                ));
                lines.extend(comes_back(list));
            }
            _ => lines.push(format!("+ {}: {}", item_text(item), t!("preset.says_on"))),
        }
    }
    if widenings.contains(&Widening::DeveloperOn) {
        lines.push(t!("preset.confirm_until_start").into_owned());
    }
    lines
}

fn opening_item(what: Opening) -> Item {
    match what {
        Opening::StandingCounts => Item::Standing,
        Opening::DeveloperOn => Item::Developer,
        Opening::DeveloperSshOn => Item::DeveloperSsh,
        Opening::LevelOn(level) => Item::Level(level),
    }
}

fn narrowing_item(what: Narrowing) -> Item {
    match what {
        Narrowing::LevelOff(level) => Item::Level(level),
        Narrowing::StandingHeld => Item::Standing,
        Narrowing::DeveloperSshOff => Item::DeveloperSsh,
        Narrowing::DeveloperOff => Item::Developer,
        Narrowing::DeveloperEndsAtStart => Item::DeveloperEndsAtStart,
        Narrowing::HookAsks => Item::Hook,
        Narrowing::RecordOn => Item::Record,
        Narrowing::VaultLocksWithin(_) => Item::VaultLock,
    }
}

/// What came of the click on "Apply": first what follows, then each thing that
/// does not last.
pub fn narrowed_text(narrowed: &PresetNarrowed) -> Vec<String> {
    let mut said = vec![match &narrowed.next {
        PresetNext::Done => t!("preset.applied"),
        PresetNext::Ask(_) => t!("preset.applied_and_asks"),
        PresetNext::ShowAgain => t!("preset.overtaken"),
        PresetNext::NotNow(Gives::VaultLocked) => t!("preset.not_now_locked"),
        PresetNext::NotNow(_) => t!("preset.not_now_unreadable"),
        PresetNext::NotAllTaken => t!("preset.not_all_taken"),
        PresetNext::NotLogged => t!("preset.not_logged"),
    }
    .into_owned()];
    said.extend(narrowed.taken.iter().filter_map(|(what, how)| {
        let how = match how {
            Taken::Kept => return None,
            Taken::ThisRunOnly => t!("preset.taken_this_run"),
            Taken::Not => t!("preset.taken_not"),
        };
        Some(format!("{}: {how}", item_text(narrowing_item(*what))))
    }));
    said
}

/// What came of the yes; `why` is what the gate says where nothing did.
pub fn opened_text(opened: &PresetOpened, why: Option<&Void>) -> Vec<String> {
    match opened {
        PresetOpened::All => vec![t!("preset.opened").into_owned()],
        PresetOpened::Overtaken | PresetOpened::NotLogged => vec![match why {
            Some(why) => void_texts::preset_void(why),
            None if *opened == PresetOpened::NotLogged => t!("preset.not_logged").into_owned(),
            None => t!("preset.overtaken").into_owned(),
        }],
        PresetOpened::Failed { at, left_open } => {
            let what = item_text(opening_item(*at));
            let mut said = vec![t!("preset.failed", what = what).into_owned()];
            said.extend(why.map(void_texts::why_text));
            if !left_open.is_empty() {
                let left: Vec<String> = (left_open.iter())
                    .map(|what| item_text(opening_item(*what)))
                    .collect();
                said.push(t!("preset.failed_left_open", what = left.join(", ")).into_owned());
            }
            said
        }
    }
}

pub fn not_saved_text(why: NotSaved) -> String {
    match why {
        NotSaved::NoName => t!("preset.save_no_name"),
        NotSaved::Full => t!("preset.save_full", count = MAX_OWN),
        NotSaved::VaultLocked => t!("preset.save_vault_locked"),
        NotSaved::NotKnown => t!("preset.save_not_known"),
        NotSaved::Changed => t!("preset.save_changed"),
        NotSaved::NoSuchPreset => t!("preset.not_compared"),
        NotSaved::NotKept => t!("preset.save_not_kept"),
    }
    .into_owned()
}

/// What of the present does not come along into a saved preset.
pub fn left_out_text(what: LeftOut) -> String {
    match what {
        LeftOut::DeveloperStays => t!("preset.left_out_developer_stays"),
        LeftOut::HookOnlyBars => t!("preset.left_out_hook"),
        LeftOut::RecordOff => t!("preset.left_out_record_off"),
        LeftOut::RecordPrompts => t!("preset.left_out_record_prompts"),
    }
    .into_owned()
}
