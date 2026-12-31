//! The section about settings presets on the page "Settings"
//! (`docs/SPEC.md`, "Einstellungsvorlagen"; `docs/VORLAGEN-BAUPLAN.md`, V8):
//! it says what holds and what the chosen preset wants otherwise, shows what
//! a preset would change with what opens and what gets stricter apart, and
//! asks its owner to apply one only with a click on "Apply" (V9).
//!
//! Where things are comes from where the page says its parts are.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    px, size, Bounds, Entity, Focusable, Modifiers, Pixels, TestAppContext, VisualTestContext,
};
use mimir_core::access::{
    Allows, Approval, DeveloperMode, ListedPreset, OwnStanding, PresetNarrowed, PresetNext,
    StandingList, Widening,
};
use mimir_core::claude_hooks;
use mimir_core::presets::apply::Taken;
use mimir_core::presets::plan::{Change, Gives, HookEntry, Narrowing, Opening, Posture};
use mimir_core::presets::{BuiltIn, OwnPreset, PresetId, Standing};
use mimir_proto::control::Levels;
use mimir_proto::{RecordLevel, VaultAutoLock};
use mimir_ui::ai_page::AiState;
use mimir_ui::hooks_page::HooksSetup;
use mimir_ui::page::WIDE_FROM;
use mimir_ui::page_layout::{MEDIUM_FROM, SECTIONS_FROM};
use mimir_ui::preset_view::{self, PresetsState};
use mimir_ui::settings_page::{self, PresetRequest, SettingsInfo, SettingsPage, SettingsPageEvent};
use serde_json::{json, Value};

const OWN: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
const TALL: f32 = 20000.;

type Events = Rc<RefCell<Vec<SettingsPageEvent>>>;

fn open(cx: &mut TestAppContext) -> (Entity<SettingsPage>, &mut VisualTestContext, Events) {
    cx.update(settings_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| SettingsPage::new(SettingsInfo::default(), cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &SettingsPageEvent, _| {
            events.borrow_mut().push(*event)
        })
        .detach();
    });
    cx.simulate_resize(size(px(WIDE_FROM + 1.), px(TALL)));
    cx.run_until_parked();
    (page, cx, events)
}

/// Exactly what "Production" says.
fn production() -> Posture {
    Posture {
        levels: Some(BuiltIn::Production.preset().levels),
        standing: Some(Standing::Held),
        developer: Some(DeveloperMode::LEAST),
        hook_asks: true,
        hook_entry: HookEntry::Fits,
        record: RecordLevel::Actions,
        vault_lock: Some(VaultAutoLock::After15Minutes),
        gives: Gives::Possible,
    }
}

fn state(chosen: Option<PresetId>, posture: Posture) -> PresetsState {
    PresetsState {
        chosen,
        own: Vec::new(),
        posture,
        comes_back: StandingList::of(vec![Approval::Rule(Allows::Command(vec![
            "git".to_owned(),
            "status".to_owned(),
        ]))]),
        unasked_on_hosts: 2,
    }
}

/// What the page asks of its owner about presets.
fn requests(
    page: &Entity<SettingsPage>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<PresetRequest>>> {
    let asked = Rc::<RefCell<Vec<PresetRequest>>>::default();
    cx.update(|_, cx| {
        let asked = asked.clone();
        cx.subscribe(page, move |_, request: &PresetRequest, _| {
            asked.borrow_mut().push(request.clone())
        })
        .detach();
    });
    asked
}

fn tell(page: &Entity<SettingsPage>, cx: &mut VisualTestContext, presets: PresetsState) {
    let ai = AiState {
        presets: Some(presets),
        ..AiState::default()
    };
    page.update(cx, |page, cx| page.set_presets(&ai, cx));
    cx.run_until_parked();
}

fn painted(cx: &mut VisualTestContext, name: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
    cx.debug_bounds(name)
}

fn press(cx: &mut VisualTestContext, name: &str) {
    let at = painted(cx, name).expect(name).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn is(preset: BuiltIn) -> Option<PresetId> {
    Some(PresetId::BuiltIn(preset))
}

#[gpui::test]
fn nothing_is_said_of_presets_before_the_owner_said_what_holds(cx: &mut TestAppContext) {
    let (page, cx, _) = open(cx);
    assert!(painted(cx, "settings-preset-chosen").is_none());
    page.update(cx, |page, cx| page.set_presets(&AiState::default(), cx));
    cx.run_until_parked();
    assert!(painted(cx, "settings-preset-chosen").is_none());
}

/// Fails if a difference is counted and not shown, or shown where there is
/// none.
#[gpui::test]
fn what_differs_from_the_chosen_preset_is_marked_in_its_line(cx: &mut TestAppContext) {
    let (page, cx, _) = open(cx);
    tell(&page, cx, state(is(BuiltIn::Production), production()));
    for line in 0..6 {
        assert!(painted(cx, &format!("settings-preset-holds-{line}")).is_some());
        assert!(painted(cx, &format!("settings-preset-differs-{line}")).is_none());
    }

    let later = Posture {
        vault_lock: Some(VaultAutoLock::After30Minutes),
        ..production()
    };
    tell(&page, cx, state(is(BuiltIn::Production), later));
    let differs: Vec<usize> = (0..6)
        .filter(|line| painted(cx, &format!("settings-preset-differs-{line}")).is_some())
        .collect();
    assert_eq!(differs, [5]);
}

#[test]
fn the_name_says_how_much_differs_and_is_never_believed() {
    let at_rest = state(is(BuiltIn::Production), production()).headline();
    // The label says "Observe", and level 4 is on.
    let planted = state(is(BuiltIn::Observe), production()).headline();
    let several = state(is(BuiltIn::OpenDevelopment), production()).headline();
    let none = state(None, production()).headline();
    let differs = mimir_ui::text("preset.differs_one", "en");
    assert!(!at_rest.contains(&differs), "{at_rest}");
    assert!(planted.contains(&differs), "{planted}");
    assert_eq!(none, mimir_ui::text("preset.none", "en"));
    // Two levels, the approvals, the developer mode and its SSH.
    assert!(several.contains('5'), "{several}");
}

/// SSH left on under a mode that is off counts as a difference only where
/// the preset wants the switch; then the line names it.
#[test]
fn a_switch_that_differs_is_named_also_where_the_mode_is_off() {
    let lines = preset_view::holding(&state(is(BuiltIn::OpenDevelopment), production()));
    let wanted = lines[2].preset.as_deref().expect("it differs");
    let ssh = mimir_ui::text("preset.item_developer_ssh", "en");
    assert!(wanted.contains(&ssh), "{wanted}");
    assert!(!lines[2].now.contains(&ssh), "{}", lines[2].now);
}

/// What opens and what gets stricter stand under headings of their own, told
/// apart by a sign and not by a colour, and nothing is in both.
#[test]
fn looser_and_stricter_are_told_apart_without_colour() {
    let now = Posture {
        standing: Some(Standing::Counts),
        ..production()
    };
    // From production with counting approvals to a preset that has level 2
    // and lets them rest.
    let mut mixed = BuiltIn::Production.preset();
    mixed.levels.navigate = true;
    let groups = preset_view::groups(&mixed.plan(&now));
    let of = |wanted: Change| {
        let found = groups.iter().find(|(change, ..)| *change == wanted);
        found.map(|(_, title, lines)| (title.clone(), lines.clone()))
    };
    let (opens, opening) = of(Change::Opens).expect("opens");
    let (stricter, restricting) = of(Change::Stricter).expect("stricter");
    assert_ne!(opens.chars().next(), stricter.chars().next());
    assert_eq!((opening.len(), restricting.len()), (1, 1));
    assert_ne!(opening, restricting);

    // That nothing opens is said and not left out.
    let groups = preset_view::groups(&BuiltIn::Production.preset().plan(&production()));
    let nothing = mimir_ui::text("preset.changes_nothing", "en");
    assert_eq!(groups[0].0, Change::Opens);
    assert_eq!(groups[0].2, [nothing]);
}

/// Every line of the comparison is under one heading, whatever holds.
#[test]
fn no_change_is_left_out_of_the_comparison() {
    for preset in BuiltIn::ALL {
        for gives in [Gives::Possible, Gives::VaultLocked, Gives::Unreadable] {
            let unknown = Posture {
                levels: None,
                standing: None,
                developer: None,
                hook_entry: HookEntry::NotKnown,
                vault_lock: None,
                gives,
                ..production()
            };
            for now in [production(), unknown] {
                let plan = preset.preset().plan(&now);
                let nothing = mimir_ui::text("preset.changes_nothing", "en");
                let lines: usize = preset_view::groups(&plan)
                    .iter()
                    .map(|(_, _, lines)| lines.iter().filter(|line| **line != nothing).count())
                    .sum();
                assert_eq!(lines, plan.rows().len(), "{preset:?}");
            }
        }
    }
}

/// The switches of a developer mode that is off do nothing, and applying sets
/// them the way every preset has them. Fails if "stays" says the switch as it
/// was before: the page said "ends at the next start: off", and "on" after the
/// click.
#[test]
fn what_stays_of_a_developer_mode_that_is_off_is_still_true_after_applying() {
    let everyday = BuiltIn::Everyday.preset();
    let said = |off_at_start, ssh| {
        let mode = DeveloperMode {
            on: false,
            ssh,
            off_at_start,
        };
        let now = Posture {
            developer: Some(mode),
            ..production()
        };
        let groups = preset_view::groups(&everyday.plan(&now));
        let stays = groups.iter().find(|(change, ..)| *change == Change::Same);
        stays.expect("something stays").2.clone()
    };
    // The second is what applying leaves.
    assert_eq!(said(false, true), said(true, false));
}

/// In a narrow page a value stands under its name. Fails if it starts at the
/// place of the sign instead, further out than what it belongs to.
#[gpui::test]
fn a_value_under_its_name_starts_where_the_name_does(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    tell(&page, cx, state(is(BuiltIn::Production), production()));
    for (width, beside) in [(WIDE_FROM + 1., true), (MEDIUM_FROM - 100., false)] {
        cx.simulate_resize(size(px(width), px(TALL)));
        cx.run_until_parked();
        let name = painted(cx, "settings-preset-name").expect("a name");
        let value = painted(cx, "settings-preset-now-0").expect("a value");
        if beside {
            assert!(value.left() >= name.right(), "{name:?}, {value:?}");
        } else {
            let apart = (value.left() - name.left()).abs();
            assert!(apart < px(1.), "{name:?}, {value:?}");
        }
    }
}

/// Looking at a preset shows what it would change and asks the owner for
/// nothing. Fails if the button does more than compare.
#[gpui::test]
fn comparing_shows_the_changes_and_applies_nothing(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    let asked = requests(&page, cx);
    tell(&page, cx, state(is(BuiltIn::Production), production()));
    assert!(painted(cx, "settings-preset-Opens").is_none());
    assert!(painted(cx, "settings-preset-apply").is_none());
    for (index, preset) in BuiltIn::ALL.into_iter().enumerate() {
        press(cx, &format!("settings-preset-{index}"));
        let compared = page.read_with(cx, |page, _| page.compared_preset().cloned());
        assert_eq!(compared, is(preset));
        assert!(painted(cx, "settings-preset-Opens").is_some());
        assert!(painted(cx, "settings-preset-Stricter").is_some());
    }
    assert_eq!(*events.borrow(), []);
    assert_eq!(*asked.borrow(), []);
}

/// "Apply" hands over what the page showed, by a click and by Enter on the
/// presets alike. Fails if the owner gets anything but that.
#[gpui::test]
fn applying_hands_over_what_was_shown(cx: &mut TestAppContext) {
    let (page, cx, _) = open(cx);
    let asked = requests(&page, cx);
    let state = state(is(BuiltIn::Production), production());
    tell(&page, cx, state.clone());
    // Enter before anything was looked at applies nothing.
    cx.update(|window, cx| page.focus_handle(cx).focus(window, cx));
    cx.simulate_keystrokes("tab tab enter");
    assert_eq!(*asked.borrow(), []);

    press(cx, "settings-preset-2");
    press(cx, "settings-preset-apply");
    let everyday = PresetId::BuiltIn(BuiltIn::Everyday);
    let shown = state.shown(&everyday).expect("one of Mimir's");
    let wanted = PresetRequest::Apply(Box::new(shown));
    assert_eq!(asked.borrow().as_slice(), std::slice::from_ref(&wanted));
    cx.update(|window, cx| page.focus_handle(cx).focus(window, cx));
    cx.simulate_keystrokes("tab tab enter");
    assert_eq!(*asked.borrow(), [wanted.clone(), wanted]);
}

/// What an apply brings along stands on the page before the click: each
/// approval that counts again, that the mode ends, and what ends for good.
#[test]
fn what_comes_with_it_is_said_before_the_click() {
    let text = |key: &str| mimir_ui::text(key, "en");
    let held = state(is(BuiltIn::Production), production());
    let open_mode = BuiltIn::OpenDevelopment.preset().plan(&held.posture);
    let said = preset_view::consequences(&held, &open_mode);
    assert!(
        said.iter().any(|line| line.contains("git status")),
        "{said:?}"
    );
    assert!(
        said.contains(&text("preset.confirm_until_start")),
        "{said:?}"
    );

    let developing = Posture {
        developer: Some(DeveloperMode {
            on: true,
            ssh: true,
            off_at_start: true,
        }),
        ..production()
    };
    let back = BuiltIn::Production.preset().plan(&developing);
    let said = preset_view::consequences(&held, &back);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains('2'), "the panes on hosts: {said:?}");

    let locked = Posture {
        gives: Gives::VaultLocked,
        ..production()
    };
    let plan = BuiltIn::Everyday.preset().plan(&locked);
    let said = preset_view::consequences(&held, &plan);
    assert_eq!(said[0], text("preset.opens_need_vault"));
    assert_eq!(
        preset_view::apply_label(&plan),
        text("preset.apply_stricter_only")
    );
}

/// Every opening has a line in the question, and the approvals one each.
#[test]
fn the_question_names_every_opening() {
    let held = state(None, production());
    let list = [
        Widening::StandingCounts(held.comes_back.clone()),
        Widening::DeveloperOn,
        Widening::DeveloperSshOn,
        Widening::LevelOn(mimir_proto::control::Level::Write),
    ];
    let lines = preset_view::question_lines(&list);
    let openings = lines.iter().filter(|line| line.starts_with('+')).count();
    assert_eq!(openings, list.len(), "{lines:?}");
    assert!(lines.iter().any(|line| line.contains("git status")));
}

/// What does not last is named, whatever comes next. Fails if a restriction
/// that ends with this run looks like one that is kept.
#[test]
fn what_could_not_be_kept_is_said_by_name() {
    let narrowed = PresetNarrowed {
        taken: vec![
            (Narrowing::StandingHeld, Taken::ThisRunOnly),
            (Narrowing::HookAsks, Taken::Kept),
            (Narrowing::RecordOn, Taken::Not),
        ],
        next: PresetNext::NotAllTaken,
    };
    let said = preset_view::narrowed_text(&narrowed);
    assert_eq!(said[0], mimir_ui::text("preset.not_all_taken", "en"));
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[1].contains(&mimir_ui::text("preset.item_standing", "en")));
    assert!(said[2].contains(&mimir_ui::text("preset.taken_not", "en")));

    let failed = mimir_core::access::PresetOpened::Failed {
        at: Opening::DeveloperOn,
        left_open: vec![Opening::StandingCounts],
    };
    let said = preset_view::opened_text(&failed, None);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[1].contains(&mimir_ui::text("preset.item_standing", "en")));

    // Why, where the gate says it. Fails if "something changed since" is said
    // for a vault that is locked.
    let why = mimir_core::access::VoidReason::VaultLocked.into();
    let locked = mimir_ui::text("void.vault_locked", "en");
    let said = preset_view::opened_text(&failed, Some(&why));
    assert_eq!((said.len(), &said[1]), (3, &locked), "{said:?}");
    for opened in [
        mimir_core::access::PresetOpened::Overtaken,
        mimir_core::access::PresetOpened::NotLogged,
    ] {
        let said = preset_view::opened_text(&opened, Some(&why));
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].ends_with(&locked), "{said:?}");
    }
}

/// The owner's words stay until the user looks at another preset, also when
/// what holds is told anew.
#[gpui::test]
fn what_came_of_it_stays_on_the_page(cx: &mut TestAppContext) {
    let (page, cx, _) = open(cx);
    tell(&page, cx, state(None, production()));
    press(cx, "settings-preset-1");
    let said = vec!["one".to_owned(), "two".to_owned()];
    page.update(cx, |page, cx| page.say_of_presets(said, cx));
    tell(&page, cx, state(is(BuiltIn::Production), production()));
    assert!(painted(cx, "settings-preset-said-1").is_some());
    press(cx, "settings-preset-0");
    assert!(painted(cx, "settings-preset-said-0").is_none());
}

/// Saving, renaming and deleting. Fails if the page hands over other values
/// than it shows, or if one that is damaged cannot be deleted.
#[gpui::test]
fn the_users_own_presets_are_saved_renamed_and_deleted(cx: &mut TestAppContext) {
    const DAMAGED: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";
    let (page, cx, _) = open(cx);
    let asked = requests(&page, cx);
    let holds = BuiltIn::Production.preset();
    let mut state = state(None, production());
    state.own = vec![
        ListedPreset {
            id: OWN.to_owned(),
            standing: OwnStanding::Counts(OwnPreset::named("Mine", "", holds).unwrap()),
        },
        ListedPreset {
            id: DAMAGED.to_owned(),
            standing: OwnStanding::Damaged,
        },
    ];
    tell(&page, cx, state);
    press(cx, "settings-preset-field-name");
    cx.simulate_input("Evenings");
    press(cx, "settings-preset-field-note");
    cx.simulate_input("for reviews");
    press(cx, "settings-preset-save");
    // The user's own stands behind the four of Mimir.
    press(cx, "settings-preset-4");
    press(cx, "settings-preset-rename");
    press(cx, "settings-preset-delete");
    press(cx, "settings-preset-delete-1");
    let (name, note) = ("Evenings".to_owned(), "for reviews".to_owned());
    assert_eq!(
        *asked.borrow(),
        [
            PresetRequest::Save {
                name: name.clone(),
                note: note.clone(),
                shown: holds,
            },
            PresetRequest::Rename {
                id: OWN.to_owned(),
                name,
                note,
            },
            PresetRequest::Delete { id: OWN.to_owned() },
            PresetRequest::Delete {
                id: DAMAGED.to_owned(),
            },
        ]
    );
}

#[gpui::test]
fn the_arrow_keys_go_from_preset_to_preset_and_stop_at_the_ends(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    tell(&page, cx, state(None, production()));
    cx.update(|window, cx| page.focus_handle(cx).focus(window, cx));
    // The text size, then the presets.
    cx.simulate_keystrokes("tab tab");
    let mut seen = Vec::new();
    for keys in ["right", "right", "right", "right", "right", "left"] {
        cx.simulate_keystrokes(keys);
        let compared = page.read_with(cx, |page, _| page.compared_preset().cloned());
        seen.push(compared);
    }
    assert_eq!(
        seen,
        [
            is(BuiltIn::Observe),
            is(BuiltIn::Production),
            is(BuiltIn::Everyday),
            is(BuiltIn::OpenDevelopment),
            is(BuiltIn::OpenDevelopment),
            is(BuiltIn::Everyday),
        ]
    );
    assert_eq!(*events.borrow(), []);
}

/// One of the user's says that it is theirs, and only one that counts can be
/// compared.
#[test]
fn an_own_preset_never_passes_for_one_of_mimir_and_counts_only_with_its_seal() {
    let own = OwnPreset::named(
        "Production: everything asks",
        "",
        BuiltIn::OpenDevelopment.preset(),
    )
    .expect("a name");
    let id = PresetId::Own(OWN.to_owned());
    for (standing, counts) in [
        (OwnStanding::Counts(own.clone()), true),
        (OwnStanding::NotTold(own.clone()), false),
        (OwnStanding::Unconfirmed(own), false),
        (OwnStanding::Damaged, false),
    ] {
        let mut state = state(Some(id.clone()), production());
        state.own = vec![ListedPreset {
            id: OWN.to_owned(),
            standing,
        }];
        let mimirs = state.name(&PresetId::BuiltIn(BuiltIn::Production));
        assert_ne!(state.name(&id), mimirs);
        assert_eq!(state.choices().contains(&id), counts);
        assert_eq!(state.plan(&id).is_some(), counts);
    }
}

/// Everything a yes would be about stands in the line on the page "AI".
#[test]
fn a_preset_to_confirm_shows_all_its_values() {
    let own = OwnPreset::named("Mine", "for reviews", BuiltIn::OpenDevelopment.preset());
    let content = serde_json::to_value(own.expect("a name")).unwrap();
    let said = preset_view::values_in(&content);
    for key in [
        "preset.item_levels",
        "preset.item_standing",
        "preset.item_developer",
        "preset.item_developer_ssh",
        "preset.item_hook",
        "preset.item_record",
        "preset.item_vault_lock",
    ] {
        assert!(said.contains(&mimir_ui::text(key, "en")), "{key}: {said}");
    }
    assert!(said.contains("for reviews"));
    let broken = preset_view::values_in(&json!({"name": "Mine"}));
    assert_eq!(broken, mimir_ui::text("preset.damaged", "en"));
}

/// At each step of width nothing of the section runs past the page or over
/// the line above it.
#[gpui::test]
fn the_lines_stand_apart_and_inside_the_page_at_every_width(cx: &mut TestAppContext) {
    let (page, cx, _) = open(cx);
    let open_mode = Posture {
        levels: Some(Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        }),
        standing: Some(Standing::Counts),
        developer: Some(DeveloperMode {
            on: true,
            ssh: true,
            off_at_start: false,
        }),
        hook_entry: HookEntry::OnlyBars,
        ..production()
    };
    tell(&page, cx, state(is(BuiltIn::Observe), open_mode));
    for width in [
        320.,
        MEDIUM_FROM + 1.,
        SECTIONS_FROM + 1.,
        WIDE_FROM + 1.,
        3. * WIDE_FROM,
    ] {
        cx.simulate_resize(size(px(width), px(TALL)));
        cx.run_until_parked();
        press(cx, "settings-preset-0");
        let main = painted(cx, "settings-main").expect("the main part");
        let mut names: Vec<String> = vec!["settings-preset-chosen".to_owned()];
        names.extend((0..6).map(|line| format!("settings-preset-holds-{line}")));
        names.extend(
            [
                "not-covered",
                "Opens",
                "Stricter",
                "apply",
                "field-name",
                "field-note",
                "save",
            ]
            .map(|part| format!("settings-preset-{part}")),
        );
        let mut above: Option<Bounds<Pixels>> = None;
        for name in names {
            let line = painted(cx, &name).unwrap_or_else(|| panic!("{width}: {name}"));
            assert!(line.right() <= main.right() + px(0.5), "{width}: {name}");
            assert!(line.left() >= main.left(), "{width}: {name}");
            if let Some(above) = above {
                assert!(line.top() >= above.bottom() - px(0.5), "{width}: {name}");
            }
            above = Some(line);
        }
    }
}

fn setup(program: &Path, mimir_file: &Path, hooks: Option<Value>) -> HooksSetup {
    if let Some(hooks) = hooks {
        let bytes = serde_json::to_vec(&json!({ "hooks": hooks })).unwrap();
        std::fs::write(mimir_file, bytes).unwrap();
    }
    HooksSetup {
        mimir_file: Some(mimir_file.to_owned()),
        hook_program: Some(program.to_owned()),
        ..HooksSetup::default()
    }
}

/// Fails if an entry with a bar list is taken for one that asks, or a file
/// that does not read for one without the hook.
#[test]
fn the_entry_of_the_checking_hook_is_read_from_the_settings_of_claude_code() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("mimir-hook");
    let file = directory.path().join("settings.json");
    assert_eq!(
        preset_view::hook_entry(&HooksSetup::default()),
        HookEntry::NotKnown
    );
    assert_eq!(
        preset_view::hook_entry(&setup(&program, &file, None)),
        HookEntry::NotSetUp
    );

    let asks = claude_hooks::check_command(&program);
    let bars = [vec!["rm".to_owned()]];
    let bar = claude_hooks::check_command_with(&program, Some(&bars)).expect("a word");
    for (command, entry) in [(asks, HookEntry::Fits), (bar, HookEntry::OnlyBars)] {
        let hooks = claude_hooks::add_checking(&Value::Null, &command).expect("hooks");
        let setup = setup(&program, &file, Some(hooks));
        assert_eq!(preset_view::hook_entry(&setup), entry, "{command}");
    }

    std::fs::write(&file, b"{").unwrap();
    assert_eq!(
        preset_view::hook_entry(&setup(&program, &file, None)),
        HookEntry::NotKnown
    );
}

/// `docs/SPEC.md`, "Jede Meldung lässt sich schließen": what came of it is
/// closed, and then listed by the page itself.
#[gpui::test]
fn what_came_of_it_can_be_closed_and_is_listed(cx: &mut TestAppContext) {
    let (page, cx, _) = open(cx);
    tell(&page, cx, state(None, production()));
    let said = vec!["one".to_owned(), "two".to_owned()];
    page.update(cx, |page, cx| page.say_of_presets(said, cx));
    press(cx, "settings-preset-said-close");
    assert!(painted(cx, "settings-preset-said-0").is_none());
    assert!(painted(cx, "settings-closed-0").is_some());
}

// The states of the section (docs/UI-SEITEN.md, "Die Teile einer Seite").

/// The mark of a line of "what holds now" is read off what the core says;
/// only the developer mode that is on is to be looked at, and what cannot
/// be told is missing. Fails if "off" or "not set up" is shown as on, or if
/// a line the preset leaves alone gets a mark.
#[test]
fn a_line_of_what_holds_is_marked_by_what_the_core_says() {
    use mimir_core::presets::plan::{Item, Says};
    use mimir_ui::page_parts::Status;

    for (item, says, status) in [
        (Item::Developer, Says::On, Some(Status::Risky)),
        (Item::Developer, Says::Off, Some(Status::Off)),
        (Item::Standing, Says::Counts, Some(Status::On)),
        (Item::Standing, Says::Held, Some(Status::Off)),
        (Item::Hook, Says::AsksAtDangers, Some(Status::On)),
        (Item::Hook, Says::NotSetUp, Some(Status::Missing)),
        (Item::Hook, Says::NotKnown, Some(Status::Missing)),
        (
            Item::Record,
            Says::Record(RecordLevel::Off),
            Some(Status::Off),
        ),
        (
            Item::Record,
            Says::Record(RecordLevel::Actions),
            Some(Status::On),
        ),
        (Item::VaultLock, Says::NoVault, Some(Status::Missing)),
        (Item::VaultLock, Says::Untouched, None),
    ] {
        let found = preset_view::status_of(item, says);
        assert_eq!(found, status, "{item:?} {says:?}");
    }
}

/// What holds as "Production" says it: no line differs, the developer mode
/// is off. The lines say so with their marks, and none is to be looked at.
/// Fails if a line loses its state on the way to the page, or if the four
/// levels, which have no one state, get one.
#[test]
fn the_lines_of_what_holds_carry_their_states() {
    use mimir_ui::page_parts::Status;

    let lines = preset_view::holding(&state(is(BuiltIn::Production), production()));
    let states: Vec<Option<Status>> = lines.iter().map(|line| line.status).collect();
    assert_eq!(states.len(), 6);
    assert_eq!(states[0], None, "the levels: {lines:?}");
    assert!(states[1..].iter().all(Option::is_some), "{lines:?}");
    assert!(!states.contains(&Some(Status::Risky)), "{lines:?}");
}

/// The section says in the list of the sections how it stands, and a value
/// still starts where its name does, behind the mark of its state. Fails if
/// the list of the sections has no mark for the section, or if a mark
/// pushes its value away from under the name.
#[gpui::test]
fn the_section_and_its_lines_show_their_marks(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    tell(&page, cx, state(is(BuiltIn::Production), production()));
    // The preset is the first section of the page.
    let mark = painted(cx, "settings-sections-0-mark").expect("the mark of the section");
    let name = painted(cx, "settings-sections-0").expect("its name in the list");
    assert!(mark.left() >= name.left() && mark.right() <= name.right());
    assert!(painted(cx, "settings-sections-legend").is_some());

    cx.simulate_resize(size(px(MEDIUM_FROM - 100.), px(TALL)));
    cx.run_until_parked();
    // No list here: the bar names the section, with its mark, and says on
    // a line of its own what the marks mean.
    assert!(painted(cx, "settings-section-bar-mark").is_some());
    let bar = painted(cx, "settings-section-bar").expect("the bar");
    let legend = painted(cx, "settings-section-bar-legend").expect("its legend");
    assert!(legend.top() >= bar.top() && legend.bottom() <= bar.bottom() + px(0.5));
    let name = painted(cx, "settings-preset-name").expect("a name");
    for line in 0..6 {
        let value = painted(cx, &format!("settings-preset-now-{line}")).expect("a value");
        let apart = (value.left() - name.left()).abs();
        assert!(apart < px(1.), "line {line}: {name:?}, {value:?}");
    }
}
