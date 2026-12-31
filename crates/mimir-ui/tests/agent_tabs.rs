//! The tabs of the agents (`docs/SPEC.md`, "Fensterleiste und Tabs der
//! Agenten"), as far as they are decided without a window: their order,
//! which of them have a slot at a width, what gives way in a narrow slot,
//! what a tab marks, and what it says on hover. The strip in the window is
//! in `workspace_agent_tabs.rs`.

use mimir_proto::PaneId;
use mimir_ui::agent_tabs::{
    hover_lines, least_needed, parts, plan, rows_in_order, AgentTab, GUESSED_MARK, MORE_WIDTH,
    SLOT_REST, TAB_GAP, TAB_LEAST, TAB_MOST,
};
use mimir_ui::sidebar::{
    AgentRow, DirectoryGroup, FolderGroup, HostGroup, Manager, Overview, Tally,
};
use mimir_ui::tags::{self, Tag, TagLook};
use mimir_ui::theme::{AgentKind, AgentState};

/// The line of a pane with Claude Code in it, as the sidebar is given it.
fn row(pane: u64, label: &str, state: Option<AgentState>) -> AgentRow {
    AgentRow {
        pane: PaneId(pane),
        label: label.to_owned(),
        agent: Some(AgentKind::ClaudeCode),
        state,
        tool: None,
        minimized: false,
        digit: u8::try_from(pane).ok().filter(|digit| *digit <= 9),
        manager: Manager::default(),
        host: None,
        tags: Vec::new(),
    }
}

fn tab(pane: u64, state: Option<AgentState>) -> AgentTab {
    AgentTab::of(&row(pane, "agent", state), None, false, false)
}

/// Thirty agents at work, with these waiting.
fn thirty(waiting: &[u64]) -> Vec<AgentTab> {
    (1..=30)
        .map(|pane| {
            let state = if waiting.contains(&pane) {
                AgentState::Waiting
            } else {
                AgentState::Working
            };
            tab(pane, Some(state))
        })
        .collect()
}

fn panes(tabs: &[AgentTab], shown: &[usize]) -> Vec<u64> {
    shown.iter().map(|place| tabs[*place].row.pane.0).collect()
}

/// What the tabs have of a window this wide where Mimir draws its bar: the
/// padding at the left, the room to drag and three controls are taken off
/// (`workspace/titlebar.rs`).
fn room_in(window: f32) -> f32 {
    window - 8. - 48. - 3. * 24.
}

/// Fails if the tabs stand in another order than the lines of the sidebar
/// (the digits on them would then name other panes than Alt+digit reaches):
/// the folders first, then the hosts with their directories.
#[test]
fn the_tabs_follow_the_order_of_the_sidebar() {
    let overview = Overview {
        hosts: vec![
            HostGroup {
                host: "this machine".to_owned(),
                directories: vec![
                    DirectoryGroup {
                        path: "~/a".to_owned(),
                        rows: vec![row(3, "three", None), row(1, "one", None)],
                    },
                    DirectoryGroup {
                        path: "~/b".to_owned(),
                        rows: vec![row(4, "four", None)],
                    },
                ],
                without_pane: Vec::new(),
            },
            HostGroup {
                host: "build".to_owned(),
                directories: vec![DirectoryGroup {
                    path: String::new(),
                    rows: vec![row(2, "two", None)],
                }],
                without_pane: Vec::new(),
            },
        ],
        profiles: Vec::new(),
        folders: vec![FolderGroup {
            id: "f".to_owned(),
            name: "project".to_owned(),
            rows: vec![row(7, "seven", None)],
        }],
    };
    let order: Vec<u64> = rows_in_order(&overview)
        .into_iter()
        .map(|row| row.pane.0)
        .collect();
    assert_eq!(order, [7, 3, 1, 4, 2]);
}

/// Fails if a tab is left out or cut while all of them fit, or if slots
/// differ in width: every slot is as wide as every other.
#[test]
fn every_tab_has_a_slot_where_they_fit_and_no_slot_is_wider_than_the_most() {
    let tabs: Vec<AgentTab> = (1..=3).map(|pane| tab(pane, None)).collect();
    let wide = plan(&tabs, room_in(1500.));
    assert_eq!(wide.shown, [0, 1, 2]);
    assert_eq!(wide.width, TAB_MOST);
    assert_eq!(wide.hidden, Tally::default());
    assert!(!wide.counts());

    // Eight share what a window of 640 has, each at least the least.
    let tabs: Vec<AgentTab> = (1..=8).map(|pane| tab(pane, None)).collect();
    let narrow = plan(&tabs, room_in(640.));
    assert_eq!(narrow.shown.len(), 8);
    assert!(narrow.width >= TAB_LEAST && narrow.width < TAB_MOST);
    let used = 8. * narrow.width + 7. * TAB_GAP;
    assert!(used <= room_in(640.) + 0.01, "{used}");

    // No tab at all is no slot at all.
    let none = plan(&[], room_in(640.));
    assert!(none.shown.is_empty() && !none.counts());
}

/// The rule of the strip. Fails if an agent that waits has no slot while
/// one that works has one: with thirty agents in a window of 640 pixels,
/// whichever of them wait.
#[test]
fn what_waits_has_a_slot_with_thirty_agents_at_640_pixels() {
    for waiting in [vec![30], vec![1], vec![17, 25, 28], vec![9, 10, 29, 30]] {
        let tabs = thirty(&waiting);
        let planned = plan(&tabs, room_in(640.));
        let shown = panes(&tabs, &planned.shown);
        assert!(shown.len() < 30, "thirty do not fit: {shown:?}");
        for pane in &waiting {
            assert!(
                shown.contains(pane),
                "{pane} waits and is not shown: {shown:?}"
            );
        }
        // The count says how many have no slot, and lights no lamp: nobody
        // who waits is among them.
        assert_eq!(planned.hidden.rows, 30 - shown.len());
        assert_eq!(planned.hidden.waiting, 0);
        assert_eq!(planned.hidden.lamp(), None);
        // The slots and the count fit into the room.
        let slots = shown.len() as f32;
        let used = slots * planned.width + slots * TAB_GAP + MORE_WIDTH;
        assert!(used <= room_in(640.) + 0.01, "{used}");
    }
}

/// Fails if the tabs with a slot are sorted by urgency: they stand in the
/// order of the sidebar, so that a digit means one pane everywhere.
#[test]
fn the_tabs_with_a_slot_keep_the_order_of_the_sidebar() {
    let tabs = thirty(&[25, 28]);
    let planned = plan(&tabs, room_in(640.));
    let shown = panes(&tabs, &planned.shown);
    let mut sorted = shown.clone();
    sorted.sort_unstable();
    assert_eq!(shown, sorted);
    // The others are taken from the front.
    assert_eq!(shown[0], 1);
    assert_eq!(&shown[shown.len() - 2..], [25, 28]);
}

/// Fails if a failure or the pane with the keyboard loses its slot to an
/// agent that only works, or if a failure goes before someone who waits.
#[test]
fn after_who_waits_come_who_failed_and_the_pane_with_the_keyboard() {
    let mut tabs = thirty(&[30]);
    tabs[26] = tab(27, Some(AgentState::Failed));
    tabs[19].active = true;
    let planned = plan(&tabs, room_in(640.));
    let shown = panes(&tabs, &planned.shown);
    for pane in [20, 27, 30] {
        assert!(shown.contains(&pane), "{pane}: {shown:?}");
    }

    // One slot: whoever waits has it.
    let one = plan(&tabs, MORE_WIDTH + TAB_GAP + TAB_LEAST);
    assert_eq!(panes(&tabs, &one.shown), [30]);
    // The failure without a slot lights the count red, since nobody who
    // waits is hidden.
    assert_eq!(one.hidden.failed, 1);
    assert_eq!(
        one.hidden.lamp(),
        Some((mimir_ui::theme::FAILED, 1)),
        "the lamp of a folded group"
    );
}

/// Fails if agents that wait can go out of sight without a word: where
/// more wait than there are slots, the count is a lit lamp with their
/// number.
#[test]
fn the_count_lights_the_amber_lamp_when_more_wait_than_there_are_slots() {
    let waiting: Vec<u64> = (1..=30).collect();
    let tabs = thirty(&waiting);
    let planned = plan(&tabs, room_in(640.));
    let hidden = 30 - planned.shown.len();
    assert!(hidden > 0);
    assert_eq!(planned.hidden.waiting, hidden);
    assert_eq!(
        planned.hidden.lamp(),
        Some((mimir_ui::theme::WAITING, hidden))
    );
}

/// Fails if a slot can be so narrow that a mark which is never cut has no
/// room in it: the mark of the state, `?`, the sign of isolation and the
/// mark of an AI that runs commands unasked.
#[test]
fn what_is_never_cut_fits_into_the_narrowest_slot() {
    let mut row = row(12, "a pane with every mark", Some(AgentState::Waiting));
    row.tags = vec![
        Tag {
            text: "AI unasked".to_owned(),
            look: TagLook::Unasked,
        },
        tags::isolated_tag(),
    ];
    let every_mark = AgentTab::of(&row, Some("build".to_owned()), true, true);
    assert!(every_mark.isolated && every_mark.unasked.is_some());
    assert!(every_mark.looks_guessed());
    assert!(
        least_needed(&every_mark) <= TAB_LEAST,
        "{} in {TAB_LEAST}",
        least_needed(&every_mark)
    );
    // In the narrowest slot only what gives way is gone.
    let narrow = parts(&every_mark, TAB_LEAST);
    assert!(!narrow.digit && !narrow.host && !narrow.minimized);
}

/// Fails if the name is squeezed to nothing for the host, or if the digit
/// goes before the host does: the host gives way first.
#[test]
fn the_host_gives_way_first_and_the_digit_last() {
    let mut row = row(3, "api-gateway", Some(AgentState::Working));
    row.minimized = true;
    let tab = AgentTab::of(&row, Some("build-box".to_owned()), false, false);

    let wide = parts(&tab, TAB_MOST);
    assert!(wide.digit && wide.minimized && wide.host);

    // Narrower, the host is the first to go.
    let widths = (0..=200).map(|step| TAB_MOST - step as f32);
    let mut seen = Vec::new();
    for width in widths.filter(|width| *width >= TAB_LEAST) {
        let shows = parts(&tab, width);
        let now = (shows.digit, shows.minimized, shows.host);
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    // A tab without marks keeps its digit down to the narrowest slot.
    assert_eq!(
        seen,
        [
            (true, true, true),
            (true, true, false),
            (true, false, false),
        ]
    );

    // With every mark that is never cut the digit gives way as well, last:
    // a little wider it is back, before the mark of the minimised pane.
    let mut marked = row.clone();
    marked.tags = vec![
        tags::isolated_tag(),
        Tag {
            text: "AI unasked".to_owned(),
            look: TagLook::Unasked,
        },
    ];
    let marked = AgentTab::of(&marked, Some("build-box".to_owned()), true, false);
    let least = parts(&marked, TAB_LEAST);
    assert!(!least.digit && !least.minimized && !least.host);
    let wider = parts(&marked, least_needed(&marked) + 28.);
    assert!(wider.digit && !wider.minimized && !wider.host);
}

/// Fails if a tab marks a pane otherwise than its line in the sidebar
/// does: the marks are read from the tags of that line.
#[test]
fn a_tab_marks_what_the_tags_of_its_line_mark() {
    let plain = AgentTab::of(&row(1, "one", None), None, false, false);
    assert!(!plain.isolated && plain.unasked.is_none());

    let mut isolated = row(2, "two", Some(AgentState::Done));
    isolated.tags = vec![tags::isolated_tag()];
    assert!(AgentTab::of(&isolated, None, false, false).isolated);

    // The sign of the header counts as the word does.
    let mut sign = row(3, "three", None);
    sign.tags = vec![tags::isolated_sign_tag()];
    assert!(AgentTab::of(&sign, None, false, false).isolated);

    // And so does an isolation in another window.
    let mut elsewhere = row(3, "three", None);
    elsewhere.tags = vec![tags::isolated_elsewhere_tag()];
    assert!(AgentTab::of(&elsewhere, None, false, false).isolated);

    let mut unasked = row(4, "four", None);
    unasked.tags = vec![Tag {
        text: "AI unasked".to_owned(),
        look: TagLook::Unasked,
    }];
    let tab = AgentTab::of(&unasked, None, false, false);
    assert_eq!(tab.unasked.as_deref(), Some("AI unasked"));
    assert!(!tab.isolated);
}

/// Fails if a state that is not known is shown as a guess (there is
/// nothing to doubt), or a state a hook told is.
#[test]
fn only_a_state_no_hook_told_looks_guessed() {
    let from_the_file = AgentTab::of(&row(1, "one", Some(AgentState::Waiting)), None, true, false);
    assert!(from_the_file.looks_guessed());
    assert!(from_the_file.waits(), "a guess still lights the lamp");
    let told = AgentTab::of(
        &row(1, "one", Some(AgentState::Waiting)),
        None,
        false,
        false,
    );
    assert!(!told.looks_guessed());
    let unknown = AgentTab::of(&row(1, "one", None), None, true, false);
    assert!(!unknown.looks_guessed());
    assert_eq!(GUESSED_MARK, "?");
}

/// Fails if the first line on hover is anything but the name the sidebar
/// has (an agent's words would then be set as Mimir's), or if the words
/// leave out where the state comes from, the host or what isolation means.
#[test]
fn the_words_on_hover_begin_with_the_name_and_say_the_rest_in_mimirs_words() {
    let mut row = row(3, "api-gateway", Some(AgentState::Waiting));
    row.tags = vec![tags::isolated_tag()];
    let tab = AgentTab::of(&row, Some("build-box".to_owned()), true, false);
    let lines = hover_lines(&tab);
    assert_eq!(lines[0], "api-gateway");
    let rest = lines[1..].join("\n");
    assert!(rest.contains("Claude Code"), "{rest}");
    assert!(
        rest.contains(&mimir_ui::overview_page::agent_state_text(Some(
            AgentState::Waiting
        ))),
        "{rest}"
    );
    // The tests run in English, the language the program falls back to.
    assert!(
        rest.contains(&mimir_ui::text("agent_tabs.hover_guessed", "en")),
        "{rest}"
    );
    assert!(rest.contains("build-box"), "{rest}");
    assert!(
        rest.contains(&tags::hover_words(&tags::isolated_tag()).expect("words")),
        "{rest}"
    );
    // The keys that lead there: the digit of the sidebar.
    assert_eq!(lines.last().map(String::as_str), Some("Alt+3"));

    // A plain tab says no more than there is.
    let plain = AgentTab::of(&row_without_marks(), None, false, false);
    assert_eq!(hover_lines(&plain).len(), 2, "{:?}", hover_lines(&plain));
}

/// A line beyond the ninth, with a state a hook told: no digit, no mark.
fn row_without_marks() -> AgentRow {
    row(12, "twelve", Some(AgentState::Working))
}

/// Fails if a text of the strip is missing in one language, or says the
/// same word for word in both (a text left untranslated).
#[test]
fn the_texts_of_the_strip_are_there_in_german_and_english() {
    for key in [
        "agent_tabs.none",
        "agent_tabs.new_pane",
        "agent_tabs.hover_guessed",
        "agent_tabs.hover_minimized",
        "agent_tabs.more_one",
        "agent_tabs.more_many",
        "keys.next_agent",
        "keys.previous_agent",
        "window_bar.minimise",
        "window_bar.maximise",
        "window_bar.restore",
        "window_bar.leave_fullscreen",
        "window_bar.close",
        "window_bar.title",
        "window_bar.about",
        "window_bar.stands_own",
        "window_bar.stands_system",
        "window_bar.holds_own",
        "window_bar.holds_system_chosen",
        "window_bar.holds_system_for_speed",
        "window_bar.holds_system_insists",
        "window_bar.holds_own_for_want",
        "window_bar.choice_auto",
        "window_bar.choice_mimir",
        "window_bar.choice_system",
        "window_bar.choices",
        "window_bar.cost",
        "window_bar.kept",
        "notice.window_bar_not_kept",
    ] {
        let (german, english) = (mimir_ui::text(key, "de"), mimir_ui::text(key, "en"));
        assert_ne!(german, key, "German is missing: {key}");
        assert_ne!(english, key, "English is missing: {key}");
        assert_ne!(german, english, "{key} is the same in both languages");
    }
    // The empty strip names both agents Mimir knows, in both languages.
    for locale in ["de", "en"] {
        let said = mimir_ui::text("agent_tabs.none", locale);
        for agent in [AgentKind::ClaudeCode, AgentKind::OpenCode] {
            assert!(said.contains(agent.name()), "{locale}: {said}");
        }
    }
}

/// Fails if the rest of a slot is another time than the rest of a link:
/// one rule, one number.
#[test]
fn a_slot_rests_as_long_as_a_link() {
    assert_eq!(SLOT_REST, mimir_ui::terminal::LINK_REST);
}
