//! The settings presets as a model (`mimir_core::presets`; `docs/SPEC.md`,
//! "Einstellungsvorlagen"): what the four of Mimir say, what applying one
//! does from every state a machine can be in, and that nothing opens without
//! the yes to exactly the list that was shown.

use mimir_core::access::DeveloperMode;
use mimir_core::presets::apply::{narrow, open, Next, Opened, Question, Switches, Taken};
use mimir_core::presets::plan::{
    Change, Gives, HookEntry, Item, LeftOut, Narrowing, Opening, Posture, Says,
};
use mimir_core::presets::{
    ActiveValue, BuiltIn, Developer, OwnPreset, Preset, PresetId, Standing, MAX_NAME,
};
use mimir_proto::control::{Level, Levels};
use mimir_proto::{RecordLevel, VaultAutoLock};
use serde_json::json;

/// A machine that does what it is told, and can be made to refuse.
#[derive(Clone)]
struct Machine {
    now: Posture,
    /// These takings do not last, or do not happen.
    takes_badly: Vec<(Narrowing, Taken)>,
    refuses: Option<Opening>,
    given: Vec<Opening>,
}

impl Machine {
    fn with(now: Posture) -> Self {
        Self {
            now,
            takes_badly: Vec::new(),
            refuses: None,
            given: Vec::new(),
        }
    }

    fn levels(&mut self) -> &mut Levels {
        self.now.levels.get_or_insert(only_reading())
    }

    fn developer(&mut self) -> &mut DeveloperMode {
        self.now.developer.get_or_insert(DeveloperMode::LEAST)
    }
}

fn only_reading() -> Levels {
    Levels {
        read: true,
        navigate: false,
        write: false,
        run: false,
    }
}

fn switch(levels: &mut Levels, level: Level, on: bool) {
    match level {
        Level::Read => levels.read = on,
        Level::Navigate => levels.navigate = on,
        Level::Write => levels.write = on,
        Level::Run => levels.run = on,
    }
}

fn rank(time: VaultAutoLock) -> usize {
    let place = VaultAutoLock::ALL.iter().position(|choice| *choice == time);
    place.expect("a time there is")
}

impl Switches for Machine {
    fn posture(&self) -> Posture {
        self.now.clone()
    }

    fn take(&mut self, what: Narrowing) -> Taken {
        let badly = self.takes_badly.iter().find(|(bad, _)| *bad == what);
        let held = badly.map_or(Taken::Kept, |(_, held)| *held);
        if held == Taken::Not {
            return held;
        }
        match what {
            Narrowing::LevelOff(level) => switch(self.levels(), level, false),
            Narrowing::StandingHeld => self.now.standing = Some(Standing::Held),
            Narrowing::DeveloperSshOff => self.developer().ssh = false,
            Narrowing::DeveloperOff => self.developer().on = false,
            Narrowing::DeveloperEndsAtStart => self.developer().off_at_start = true,
            Narrowing::HookAsks => self.now.hook_asks = true,
            Narrowing::RecordOn => {
                self.now.record = self.now.record.max(RecordLevel::Actions);
            }
            Narrowing::VaultLocksWithin(most) => {
                self.now.vault_lock =
                    self.now.vault_lock.map(
                        |time| {
                            if rank(time) > rank(most) {
                                most
                            } else {
                                time
                            }
                        },
                    );
            }
        }
        held
    }

    fn give(&mut self, what: Opening) -> bool {
        if self.refuses == Some(what) {
            return false;
        }
        self.given.push(what);
        match what {
            Opening::StandingCounts => self.now.standing = Some(Standing::Counts),
            Opening::DeveloperOn => self.developer().on = true,
            Opening::DeveloperSshOn => self.developer().ssh = true,
            Opening::LevelOn(level) => switch(self.levels(), level, true),
        }
        true
    }
}

/// Mimir as it comes, with a vault that is open and the hook set up.
fn as_shipped() -> Posture {
    Posture {
        levels: Some(Levels::default()),
        standing: Some(Standing::Counts),
        developer: Some(DeveloperMode::default()),
        hook_asks: true,
        hook_entry: HookEntry::Fits,
        record: RecordLevel::Actions,
        vault_lock: Some(VaultAutoLock::After30Minutes),
        gives: Gives::Possible,
    }
}

/// Every state of the switches a machine can be in, with all of it known.
fn every_state() -> Vec<Posture> {
    let mut states = Vec::new();
    let locks = VaultAutoLock::ALL.into_iter().map(Some).chain([None]);
    let locks: Vec<_> = locks.collect();
    for bits in 0..256_u32 {
        let bit = |place: u32| bits & (1 << place) != 0;
        for record in RecordLevel::ALL {
            for vault_lock in &locks {
                states.push(Posture {
                    levels: Some(Levels {
                        read: bit(0),
                        navigate: bit(1),
                        write: bit(2),
                        run: bit(3),
                    }),
                    standing: Some(if bit(4) {
                        Standing::Counts
                    } else {
                        Standing::Held
                    }),
                    developer: Some(DeveloperMode {
                        on: bit(5),
                        ssh: bit(6),
                        off_at_start: bit(7),
                    }),
                    // Goes with a bit that has nothing to do with it, so
                    // that both of it meet every level.
                    hook_asks: bit(4) != bit(7),
                    hook_entry: HookEntry::Fits,
                    record,
                    vault_lock: *vault_lock,
                    gives: Gives::Possible,
                });
            }
        }
    }
    states
}

/// Whether `after` lets an AI do nothing that `before` did not.
fn is_no_looser(after: &Posture, before: &Posture) -> bool {
    let (levels, had) = (after.levels.unwrap(), before.levels.unwrap());
    let (mode, was) = (after.developer.unwrap(), before.developer.unwrap());
    let longest = |time: Option<VaultAutoLock>| time.map(rank);
    Level::ALL
        .iter()
        .all(|level| !levels.allows(*level) || had.allows(*level))
        && after.standing <= before.standing
        && (!mode.on || was.on)
        && (!mode.ssh || was.ssh)
        && (mode.off_at_start || !was.off_at_start)
        && (after.hook_asks || !before.hook_asks)
        && after.record >= before.record
        && longest(after.vault_lock) <= longest(before.vault_lock)
}

fn asked(next: Next) -> Question {
    match next {
        Next::Ask(question) => question,
        other => panic!("no question: {other:?}"),
    }
}

fn apply(preset: &Preset, machine: &mut Machine) {
    let shown = preset.plan(&machine.posture());
    match narrow(preset, &shown, machine).next {
        Next::Nothing => {}
        next => assert_eq!(open(asked(next), machine), Opened::All),
    }
}

#[test]
fn the_four_presets_say_what_the_spec_says() {
    let table = [
        // id, levels, standing, developer, hook asks, vault at most
        (
            "observe",
            [true, false, false, false],
            Standing::Held,
            Developer::Off,
            true,
            15,
        ),
        (
            "production",
            [true, false, false, true],
            Standing::Held,
            Developer::Off,
            true,
            15,
        ),
        (
            "everyday",
            [true, true, true, true],
            Standing::Counts,
            Developer::Off,
            true,
            30,
        ),
        (
            "open_development",
            [true, true, true, true],
            Standing::Counts,
            Developer::WithSsh,
            false,
            30,
        ),
    ];
    assert_eq!(table.len(), BuiltIn::ALL.len());
    for (built_in, row) in BuiltIn::ALL.into_iter().zip(table) {
        let (id, levels, standing, developer, hook_asks, minutes) = row;
        let preset = built_in.preset();
        assert_eq!(built_in.id(), id);
        assert_eq!(
            Level::ALL.map(|level| preset.levels.allows(level)),
            levels,
            "{id}"
        );
        assert_eq!(preset.standing, standing, "{id}");
        assert_eq!(preset.developer, developer, "{id}");
        assert_eq!(preset.hook_asks, hook_asks, "{id}");
        assert!(preset.record_on, "{id}");
        assert_eq!(preset.vault_locks_within.minutes(), Some(minutes), "{id}");
    }
}

#[test]
fn each_preset_opens_at_least_what_the_one_before_it_opens() {
    for pair in BuiltIn::ALL.windows(2) {
        let (less, more) = (pair[0].preset(), pair[1].preset());
        for level in Level::ALL {
            assert!(!less.levels.allows(level) || more.levels.allows(level));
        }
        assert!(less.standing <= more.standing);
        assert!(less.developer <= more.developer);
        assert!(less.hook_asks || !more.hook_asks);
        assert!(rank(less.vault_locks_within) <= rank(more.vault_locks_within));
        assert_ne!(less, more);
    }
}

#[test]
fn the_click_alone_never_opens_anything() {
    for state in every_state() {
        for built_in in BuiltIn::ALL {
            let preset = built_in.preset();
            let mut machine = Machine::with(state.clone());
            let shown = preset.plan(&state);
            narrow(&preset, &shown, &mut machine);
            assert!(
                is_no_looser(&machine.now, &state),
                "{built_in:?} from {state:?} gave {:?}",
                machine.now
            );
            assert!(machine.given.is_empty());
            let left = preset.plan(&machine.now).deviation();
            assert!(left.looser.is_empty(), "{built_in:?} from {state:?}");
        }
    }
}

#[test]
fn after_the_yes_the_preset_holds_and_applying_it_again_changes_nothing() {
    for state in every_state() {
        for built_in in BuiltIn::ALL {
            let preset = built_in.preset();
            let mut machine = Machine::with(state.clone());
            apply(&preset, &mut machine);
            let first = machine.now.clone();
            assert!(
                !preset.plan(&first).deviation().is_modified(),
                "{built_in:?} from {state:?} gave {first:?}"
            );
            // What a preset only bounds is never loosened, also with a yes.
            assert!(first.record >= state.record);
            assert!(first.vault_lock.map(rank) <= state.vault_lock.map(rank));
            assert!(first.hook_asks || !state.hook_asks);
            assert!(first.developer.unwrap().off_at_start);

            apply(&preset, &mut machine);
            assert_eq!(machine.now, first);
        }
    }
}

#[test]
fn production_holds_with_one_click_while_nothing_can_be_opened() {
    let preset = BuiltIn::Production.preset();
    for gives in [Gives::VaultLocked, Gives::Unreadable] {
        for mut state in every_state() {
            state.gives = gives;
            let had_level_4 = state.levels.unwrap().run;
            let mut machine = Machine::with(state);
            let shown = preset.plan(&machine.now);
            let narrowed = narrow(&preset, &shown, &mut machine);
            assert!(preset.plan(&machine.now).deviation().looser.is_empty());
            if had_level_4 && machine.now.levels.unwrap().read {
                assert_eq!(narrowed.next, Next::Nothing);
            } else {
                assert_eq!(narrowed.next, Next::NotNow(gives));
            }
        }
    }
}

#[test]
fn what_cannot_be_said_is_restricted_and_opens_only_with_a_yes() {
    let unknown = Posture {
        levels: None,
        standing: None,
        developer: None,
        ..as_shipped()
    };
    let observe = BuiltIn::Observe.preset().plan(&unknown);
    for what in [
        Narrowing::LevelOff(Level::Navigate),
        Narrowing::LevelOff(Level::Write),
        Narrowing::LevelOff(Level::Run),
        Narrowing::StandingHeld,
        Narrowing::DeveloperOff,
        Narrowing::DeveloperSshOff,
        Narrowing::DeveloperEndsAtStart,
    ] {
        assert!(observe.takes().contains(&what), "{what:?} is not taken");
    }
    let open = BuiltIn::OpenDevelopment.preset().plan(&unknown);
    for what in [
        Opening::StandingCounts,
        Opening::DeveloperOn,
        Opening::DeveloperSshOn,
        Opening::LevelOn(Level::Run),
    ] {
        assert!(open.opens().contains(&what), "{what:?} is not asked");
    }
    let row = open.rows().iter().find(|row| row.item == Item::Standing);
    assert_eq!(row.unwrap().now, Says::NotKnown);
}

#[test]
fn a_level_goes_off_for_the_machine_also_where_it_is_off_here() {
    // Level 3 is off in this window, and may be on in another one.
    let plan = BuiltIn::Production.preset().plan(&as_shipped());
    let row = plan
        .rows()
        .iter()
        .find(|row| row.item == Item::Level(Level::Write));
    assert_eq!(row.unwrap().change, Change::Same);
    assert!(plan.takes().contains(&Narrowing::LevelOff(Level::Write)));
}

#[test]
fn from_observe_to_open_development_the_question_names_every_opening() {
    let mut machine = Machine::with(as_shipped());
    apply(&BuiltIn::Observe.preset(), &mut machine);
    let preset = BuiltIn::OpenDevelopment.preset();
    let shown = preset.plan(&machine.now);
    let question = asked(narrow(&preset, &shown, &mut machine).next);
    assert_eq!(
        question.opens(),
        [
            Opening::StandingCounts,
            Opening::DeveloperOn,
            Opening::DeveloperSshOn,
            Opening::LevelOn(Level::Navigate),
            Opening::LevelOn(Level::Write),
            Opening::LevelOn(Level::Run),
        ]
    );
    assert_eq!(open(question, &mut machine), Opened::All);
    assert_eq!(machine.given.len(), 6);
}

#[test]
fn ssh_left_on_under_a_mode_that_is_off_never_comes_along_unsaid() {
    let mut state = as_shipped();
    state.developer = Some(DeveloperMode {
        on: false,
        ssh: true,
        off_at_start: true,
    });
    // Wanted: named as an opening of its own.
    let plan = BuiltIn::OpenDevelopment.preset().plan(&state);
    assert!(plan.opens().contains(&Opening::DeveloperSshOn));
    // Not wanted: it goes before the mode can come on.
    let preset = Preset {
        developer: Developer::On,
        ..BuiltIn::Everyday.preset()
    };
    let mut machine = Machine::with(state);
    apply(&preset, &mut machine);
    let mode = machine.now.developer.unwrap();
    assert!(mode.on && !mode.ssh);
}

#[test]
fn a_switch_turned_on_under_the_mode_while_the_question_stands_voids_the_yes() {
    let preset = Preset {
        developer: Developer::On,
        ..BuiltIn::Everyday.preset()
    };
    let changes: [fn(&mut DeveloperMode); 2] =
        [|mode| mode.ssh = true, |mode| mode.off_at_start = false];
    for change in changes {
        let mut machine = Machine::with(as_shipped());
        let shown = preset.plan(&machine.now);
        let question = asked(narrow(&preset, &shown, &mut machine).next);
        change(machine.developer());
        assert_eq!(open(question, &mut machine), Opened::Overtaken);
        assert!(machine.given.is_empty());
    }
}

#[test]
fn a_yes_to_another_list_opens_nothing() {
    let preset = BuiltIn::Everyday.preset();
    // Another window changes something between the comparison and the click.
    let mut machine = Machine::with(as_shipped());
    let shown = preset.plan(&machine.now);
    machine.now.standing = Some(Standing::Held);
    let next = narrow(&preset, &shown, &mut machine).next;
    let Next::ShowAgain(anew) = next else {
        panic!("not shown again: {next:?}");
    };
    assert!(anew.opens().contains(&Opening::StandingCounts));

    // And between the question and the yes.
    let question = asked(narrow(&preset, &anew, &mut machine).next);
    machine.now.levels = Some(only_reading());
    let before = machine.now.clone();
    assert_eq!(open(question, &mut machine), Opened::Overtaken);
    assert_eq!(machine.now, before);
    assert!(machine.given.is_empty());

    // The vault was locked meanwhile.
    let shown = preset.plan(&machine.now);
    let question = asked(narrow(&preset, &shown, &mut machine).next);
    machine.now.gives = Gives::VaultLocked;
    assert_eq!(open(question, &mut machine), Opened::Overtaken);
    assert!(machine.given.is_empty());
}

#[test]
fn an_opening_that_fails_takes_the_others_back() {
    let preset = BuiltIn::OpenDevelopment.preset();
    let mut start = Machine::with(as_shipped());
    apply(&BuiltIn::Observe.preset(), &mut start);
    for refused in preset.plan(&start.now).opens() {
        let mut machine = start.clone();
        machine.refuses = Some(*refused);
        let shown = preset.plan(&machine.now);
        let question = asked(narrow(&preset, &shown, &mut machine).next);
        let failed = Opened::Failed {
            at: *refused,
            left_open: Vec::new(),
        };
        assert_eq!(open(question, &mut machine), failed);
        assert!(is_no_looser(&machine.now, &start.now), "{refused:?}");
    }
}

#[test]
fn what_cannot_be_taken_back_is_said() {
    let preset = BuiltIn::Everyday.preset();
    let mut machine = Machine::with(as_shipped());
    machine.now.standing = Some(Standing::Held);
    let shown = preset.plan(&machine.now);
    let question = asked(narrow(&preset, &shown, &mut machine).next);
    machine.refuses = Some(Opening::LevelOn(Level::Run));
    machine.takes_badly = vec![(Narrowing::StandingHeld, Taken::Not)];
    assert_eq!(
        open(question, &mut machine),
        Opened::Failed {
            at: Opening::LevelOn(Level::Run),
            left_open: vec![Opening::StandingCounts],
        }
    );
}

#[test]
fn nothing_opens_beside_a_restriction_that_does_not_last() {
    let preset = BuiltIn::OpenDevelopment.preset();
    for held in [Taken::ThisRunOnly, Taken::Not] {
        // The end at the next start cannot be written: the mode would stay.
        let mut machine = Machine::with(as_shipped());
        machine.takes_badly = vec![(Narrowing::DeveloperEndsAtStart, held)];
        let shown = preset.plan(&machine.now);
        let narrowed = narrow(&preset, &shown, &mut machine);
        assert_eq!(narrowed.next, Next::NotAllTaken, "{held:?}");
        assert_eq!(narrowed.taken, [(Narrowing::DeveloperEndsAtStart, held)]);
        assert!(machine.given.is_empty());
    }
}

#[test]
fn the_hook_is_never_set_up_by_a_preset() {
    let preset = BuiltIn::Production.preset();
    let change = |hook_asks, hook_entry| {
        let plan = preset.plan(&Posture {
            hook_asks,
            hook_entry,
            ..as_shipped()
        });
        let row = plan.rows().iter().find(|row| row.item == Item::Hook);
        (
            row.unwrap().change,
            plan.takes().contains(&Narrowing::HookAsks),
        )
    };
    assert_eq!(change(true, HookEntry::Fits), (Change::Same, false));
    assert_eq!(change(false, HookEntry::Fits), (Change::Stricter, true));
    for entry in [
        HookEntry::OnlyBars,
        HookEntry::NotSetUp,
        HookEntry::NotKnown,
    ] {
        assert_eq!(change(true, entry), (Change::ByHand, false), "{entry:?}");
        assert_eq!(change(false, entry), (Change::Stricter, true), "{entry:?}");
    }
    // Missing is said beside the preset and does not make it a modified one.
    let mut machine = Machine::with(Posture {
        hook_entry: HookEntry::NotSetUp,
        ..as_shipped()
    });
    apply(&preset, &mut machine);
    let deviation = preset.plan(&machine.now).deviation();
    assert_eq!(deviation.by_hand, [Item::Hook]);
    assert!(!deviation.is_modified());
}

#[test]
fn a_stricter_choice_of_the_users_is_no_modification() {
    let mut machine = Machine::with(as_shipped());
    let preset = BuiltIn::Production.preset();
    apply(&preset, &mut machine);
    machine.now.vault_lock = Some(VaultAutoLock::After5Minutes);
    machine.now.record = RecordLevel::Prompts;
    assert!(!preset.plan(&machine.now).deviation().is_modified());

    // Opened by hand, and taken away by hand: both are.
    machine.now.levels.as_mut().unwrap().navigate = true;
    machine.now.levels.as_mut().unwrap().run = false;
    let deviation = preset.plan(&machine.now).deviation();
    assert_eq!(deviation.looser, [Item::Level(Level::Navigate)]);
    assert_eq!(deviation.stricter, [Item::Level(Level::Run)]);
    assert!(deviation.is_modified());
}

#[test]
fn after_a_start_production_and_everyday_wait_and_open_development_is_over() {
    // The levels of a run begin anew, minus what is off for the machine.
    let started = |built_in: BuiltIn, off: &[Level]| {
        let mut machine = Machine::with(as_shipped());
        apply(&built_in.preset(), &mut machine);
        let mut levels = Levels::default();
        for level in off {
            switch(&mut levels, *level, false);
        }
        machine.now.levels = Some(levels);
        machine.developer().on = false;
        machine.now
    };
    let off = [Level::Navigate, Level::Write];
    let deviation = BuiltIn::Production
        .preset()
        .plan(&started(BuiltIn::Production, &off))
        .deviation();
    assert!(deviation.looser.is_empty());
    assert_eq!(deviation.stricter, [Item::Level(Level::Run)]);

    let now = PresetId::BuiltIn(BuiltIn::OpenDevelopment).after_start();
    assert_eq!(now, PresetId::BuiltIn(BuiltIn::Everyday));
    let after = started(BuiltIn::OpenDevelopment, &[]);
    let deviation = BuiltIn::Everyday.preset().plan(&after).deviation();
    // The switch SSH is still written under the mode that ended. It gives
    // nothing, and the next click on a preset takes it off.
    assert!(deviation.looser.is_empty());
    let takes = BuiltIn::Everyday.preset().plan(&after);
    assert!(takes.takes().contains(&Narrowing::DeveloperSshOff));
    assert_eq!(
        deviation.stricter,
        [Item::Level(Level::Write), Item::Level(Level::Run)]
    );
    for other in [BuiltIn::Observe, BuiltIn::Production, BuiltIn::Everyday] {
        let id = PresetId::BuiltIn(other);
        assert_eq!(id.clone().after_start(), id);
    }
}

#[test]
fn saving_what_holds_gives_a_preset_that_holds() {
    for state in every_state() {
        let saved = state.as_preset().expect("all of it is known");
        let mode = state.developer.unwrap();
        let plan = saved.preset.plan(&state);
        assert!(plan.opens().is_empty(), "{state:?}");
        // The one thing no preset can say: that the developer mode stays.
        let stays = mode.on && !mode.off_at_start;
        let looser = plan.deviation().looser;
        assert_eq!(looser.contains(&Item::DeveloperEndsAtStart), stays);
        assert_eq!(looser.len(), usize::from(stays), "{state:?}");

        let left_out = |what| saved.left_out.contains(&what);
        assert_eq!(left_out(LeftOut::DeveloperStays), stays);
        assert_eq!(left_out(LeftOut::HookOnlyBars), !state.hook_asks);
        assert_eq!(
            left_out(LeftOut::RecordOff),
            state.record == RecordLevel::Off
        );
        assert_eq!(
            left_out(LeftOut::RecordPrompts),
            state.record == RecordLevel::Prompts
        );
    }
    let unknown = Posture {
        standing: None,
        ..as_shipped()
    };
    assert_eq!(unknown.as_preset(), None);
}

#[test]
fn an_own_preset_is_read_whole_or_not_at_all() {
    let own = OwnPreset::named(
        " Review\u{202e} evenings ",
        "",
        BuiltIn::Production.preset(),
    );
    let own = own.expect("a name");
    assert_eq!(own.name, "Review evenings");
    let stored = serde_json::to_value(&own).unwrap();
    assert_eq!(OwnPreset::sound_in(&stored), Some(own));

    let changed = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut value = stored.clone();
        change(&mut value);
        OwnPreset::sound_in(&value)
    };
    // A field nobody knows could be one that opens something.
    assert_eq!(
        changed(&|value| value["holds"]["isolated"] = json!(false)),
        None
    );
    assert_eq!(changed(&|value| value["rules"] = json!([])), None);
    assert_eq!(
        changed(&|value| value["holds"]["standing"] = json!("all")),
        None
    );
    assert_eq!(changed(&|value| value["name"] = json!("")), None);
    assert_eq!(changed(&|value| value["name"] = json!("a\nb")), None);
    let long = "x".repeat(MAX_NAME + 1);
    assert_eq!(changed(&|value| value["name"] = json!(long)), None);
    assert_eq!(
        changed(&|value| {
            value["holds"].as_object_mut().unwrap().remove("hook_asks");
        }),
        None
    );
    assert_eq!(
        OwnPreset::named(" \u{200b} ", "", BuiltIn::Observe.preset()),
        None
    );
}

#[test]
fn the_active_preset_is_named_by_its_id_alone() {
    let own = "0123456789abcdef0123456789abcdef";
    let ids = BuiltIn::ALL.map(PresetId::BuiltIn);
    for id in ids.into_iter().chain([PresetId::Own(own.to_owned())]) {
        let stored = serde_json::to_value(ActiveValue::of(&id)).unwrap();
        assert_eq!(ActiveValue::read(&stored), Some(id.clone()));
        assert_eq!(PresetId::read_named(&id.named_in_log()), Some(id));
    }
    for word in ["", "Production", "preset:observe", "../observe"] {
        assert_eq!(PresetId::read(word), None, "{word}");
        assert_eq!(ActiveValue::read(&json!({ "preset": word })), None);
    }
    let more = json!({ "preset": "observe", "levels": 4 });
    assert_eq!(ActiveValue::read(&more), None);
}
