//! The corner of the strip at the top of the window (`docs/SPEC.md`,
//! "Fensterleiste und Tabs der Agenten", "Die Ecke"), as far as it is
//! decided without a window: how wide it is over a sidebar, at what size its
//! mark is drawn, what gives way in a narrow one, which Mimir it says this
//! is, and what its control says and stands for. The corner in the window is
//! in `workspace_corner.rs`.

use mimir_proto::PaneId;
use mimir_ui::agent_tabs::{
    hover_lines, least_needed, plan, AgentTab, MORE_WIDTH, TAB_GAP, TAB_LEAST,
};
use mimir_ui::corner::{self, Identity};
use mimir_ui::shortcuts;
use mimir_ui::sidebar::{self, AgentRow, Manager, SidebarEvent};
use mimir_ui::tags;
use mimir_ui::theme::{AgentKind, AgentState, TextSize, INDENT, PAD, ROW_HEIGHT, SIDEBAR_WIDTH};
use mimir_ui::triggers::{self, Parity};
use mimir_ui::window_bar::Framing;

/// One cell of the terminal's type at the default text size, as the chrome
/// counts it.
const CELL: f32 = INDENT / 2.;
/// The side of the mark on a screen without scaling, at every text size.
const LOGO: f32 = 16.;
/// What a strip keeps beside the corner and the tabs where Mimir draws the
/// bar of the window: the room before the first tab, the room to drag and
/// three controls (`workspace/titlebar.rs`).
const REST_OWN_BAR: f32 = 8. + 48. + 3. * 24.;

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

/// Thirty agents at work, and this one waiting.
fn thirty(waiting: u64) -> Vec<AgentTab> {
    (1..=30)
        .map(|pane| {
            let state = if pane == waiting {
                AgentState::Waiting
            } else {
                AgentState::Working
            };
            AgentTab::of(&row(pane, "agent", Some(state)), None, false, false)
        })
        .collect()
}

/// The instance "dev", driven by a test.
fn dev_under_test() -> Framing {
    Framing {
        title: Some("[dev] Mimir (test mode)".to_owned()),
        instance: Some("dev".to_owned()),
        test_mode: true,
        ..Framing::default()
    }
}

/// Fails if the corner is not exactly as wide as the sidebar where the
/// window has the room: the hairline at its end would not be the edge of
/// the sidebar.
#[test]
fn the_corner_is_as_wide_as_the_sidebar_where_the_window_has_the_room() {
    let square = ROW_HEIGHT;
    for window in [640., 1500., 2560.] {
        let spare = window - REST_OWN_BAR - corner::TABS_LEAST;
        // From the least width of the sidebar to the most a drag gives it.
        for sidebar in [sidebar::least_width(), SIDEBAR_WIDTH, window / 2.] {
            assert_eq!(
                corner::width(sidebar, spare, square),
                sidebar,
                "{sidebar} in {window}"
            );
        }
    }
}

/// Fails if the corner takes the room of the tabs in a window that was made
/// narrower than the sidebar allows for: who waits would have no slot, or
/// the count of the others would be cut off.
#[test]
fn the_corner_leaves_who_waits_a_slot_in_a_window_too_narrow_for_the_sidebar() {
    let square = ROW_HEIGHT;
    for (window, sidebar) in [(640., 600.), (400., 320.), (300., SIDEBAR_WIDTH)] {
        let spare = window - REST_OWN_BAR - corner::TABS_LEAST;
        let width = corner::width(sidebar, spare, square);
        assert!(width < sidebar, "{sidebar} in {window}: {width}");
        assert!(width >= square, "{sidebar} in {window}: {width}");
        // What the tabs have then, as the strip counts it.
        let room = window - width - REST_OWN_BAR;
        let tabs = thirty(27);
        let plan = plan(&tabs, room);
        let shown: Vec<u64> = plan
            .shown
            .iter()
            .map(|place| tabs[*place].row.pane.0)
            .collect();
        assert_eq!(shown, [27], "{sidebar} in {window}: who waits has it");
        assert_eq!(plan.hidden.rows, 29, "and the others are counted");
    }
    // The least room is a slot and the count with the room between them,
    // and a pixel for rounding.
    assert_eq!(corner::TABS_LEAST, TAB_LEAST + TAB_GAP + MORE_WIDTH + 1.);
    // Whatever the window: never narrower than the square of the mark.
    assert_eq!(corner::width(SIDEBAR_WIDTH, -50., square), square);
}

/// Fails if the mark is drawn at a size between the whole parts of its
/// picture (it would be blurred), if it follows the text size, or if it
/// touches the edges of its row.
#[test]
fn the_mark_is_drawn_at_a_whole_part_of_its_picture_and_does_not_follow_the_text() {
    for size in TextSize::STEPS {
        let row = (ROW_HEIGHT * size.scale()).round();
        for factor in [1., 1.25, 1.5, 2., 3.] {
            let side = corner::logo_side(row, factor);
            let on_screen = side * factor;
            assert!(
                [16., 32., 64.]
                    .iter()
                    .any(|whole: &f32| (on_screen - whole).abs() < 0.001),
                "{size:?} at {factor}: {on_screen} pixels of the screen"
            );
            assert!(side <= row - 4., "{size:?} at {factor}: {side} in {row}");
        }
        // On a screen without scaling, and on one that doubles every pixel,
        // it is 16 pixels of the window at every text size.
        assert_eq!(corner::logo_side(row, 1.), LOGO, "{size:?}");
        assert_eq!(corner::logo_side(row, 2.), LOGO, "{size:?}");
    }
    // A higher row has the larger mark, as soon as it has the air for it.
    assert_eq!(corner::logo_side(35., 1.), 16.);
    assert_eq!(corner::logo_side(36., 1.), 32.);
    assert_eq!(corner::logo_side(68., 1.), 64.);
    // No row is too low for the mark, and a factor no screen has counts as
    // none.
    assert_eq!(corner::logo_side(10., 1.), 16.);
    assert_eq!(corner::logo_side(24., 0.), 16.);
    assert_eq!(corner::logo_side(24., f32::NAN), 16.);
}

/// Fails if the framing of the window is read another way: the user's own
/// Mimir says nothing, an instance says its name, a run a test drives says
/// so, and a title nobody named the parts of stands whole.
#[test]
fn which_mimir_this_is_comes_from_the_framing_of_the_window() {
    let own = Identity::of(&Framing::default());
    assert!(!own.says_more());
    assert_eq!(own.width(), 0.);
    assert!(own.hover_lines().is_empty());

    let both = Identity::of(&dev_under_test());
    assert_eq!(both.name.as_deref(), Some("dev"));
    assert!(both.test && both.says_more());
    // Resting on the plates says the whole title first, then what it means.
    let lines = both.hover_lines();
    assert_eq!(lines[0], "[dev] Mimir (test mode)");
    assert!(lines.contains(&mimir_ui::text("corner.instance_about", "en")));
    assert!(lines.contains(&mimir_ui::text("corner.test_about", "en")));

    let test_only = Identity::of(&Framing {
        title: Some("Mimir (test mode)".to_owned()),
        test_mode: true,
        ..Framing::default()
    });
    assert_eq!(test_only.name, None);
    assert!(test_only.test && test_only.says_more());

    // Nothing a title says beyond the name of the program is lost.
    let title_only = Identity::of(&Framing {
        title: Some("[dev] Mimir".to_owned()),
        ..Framing::default()
    });
    assert_eq!(title_only.name.as_deref(), Some("[dev] Mimir"));
    assert!(title_only.says_more());
}

/// Fails if the plates are counted narrower than their letters (they would
/// run into the first tab), or if the corner without the sidebar forgets
/// one of the things that stand behind its mark.
#[test]
fn the_corner_without_the_sidebar_counts_the_mark_the_plates_and_the_lamp() {
    let square = ROW_HEIGHT;
    let own = Identity::default();
    let dev = Identity {
        name: Some("dev".to_owned()),
        ..Identity::default()
    };
    let both = Identity::of(&dev_under_test());
    assert_eq!(dev.width(), 3. * CELL + 2. * 4.);
    let test = corner::test_word().chars().count() as f32 * CELL + 2. * 4.;
    assert_eq!(both.width(), dev.width() + corner::BESIDE + test);

    // The user's own Mimir while nobody waits: the square, nothing else.
    assert_eq!(corner::folded_width(square, &own, 0), square);
    assert_eq!(
        corner::folded_width(square, &both, 0),
        square + corner::BESIDE + both.width()
    );
    assert_eq!(
        corner::folded_width(square, &own, 2),
        square + corner::BESIDE + corner::lamp_width(2)
    );
    assert_eq!(
        corner::folded_width(square, &both, 2),
        square + 2. * corner::BESIDE + both.width() + corner::lamp_width(2)
    );
    // A number with more digits has more room.
    assert!(corner::lamp_width(12) > corner::lamp_width(2));
}

/// Fails if the name of the program ever gives way in the user's own Mimir,
/// if it does not give way before the name of an instance is cut, or if
/// the word for a test has no room in the narrowest corner.
#[test]
fn the_name_of_the_program_gives_way_first_and_the_word_for_a_test_never() {
    let least = sidebar::least_width();
    let own = Identity::default();
    let dev = Identity {
        name: Some("dev".to_owned()),
        ..Identity::default()
    };
    let test = Identity {
        test: true,
        ..Identity::default()
    };
    for size in TextSize::STEPS {
        // The mark does not grow with the text: in measures of the default
        // text size it is the larger, the smaller the text.
        let logo = LOGO / size.scale();
        assert!(corner::shows_word(least, logo, &own), "{size:?}");
        assert!(corner::shows_word(SIDEBAR_WIDTH, logo, &dev), "{size:?}");
        // The word for a test stands whole beside mark and control in the
        // narrowest corner there is.
        let needed = PAD + logo + PAD + test.width() + corner::CONTROL + 1.;
        assert!(needed <= least, "{size:?}: {needed} in {least}");
    }
    // In the narrowest corner the name of an instance stands in the place
    // of the name of the program, as it did in the first row of the sidebar.
    assert!(!corner::shows_word(least, LOGO, &dev));
    // A long name takes the place of the word at the first width too.
    let long = Identity {
        name: Some("a-long-name-here".to_owned()),
        ..Identity::default()
    };
    assert!(!corner::shows_word(SIDEBAR_WIDTH, LOGO, &long));
}

/// Fails if the control does not say what a click does, names other keys
/// than the list of the shortcuts, or keeps quiet about what the strip
/// shows while the sidebar is away.
#[test]
fn the_control_says_what_it_does_and_names_the_keys_of_the_shortcut() {
    let keys = shortcuts::all()
        .iter()
        .find(|shortcut| shortcut.label == "keys.toggle_sidebar")
        .expect("the list of the shortcuts has the key of the sidebar")
        .keys;
    for (shown, does) in [
        (true, "corner.hide_sidebar"),
        (false, "corner.show_sidebar"),
    ] {
        let lines = corner::toggle_lines(shown);
        assert_eq!(lines[0], mimir_ui::text(does, "en"), "{shown}");
        assert!(lines.contains(&shortcuts::display(keys)), "{lines:?}");
        assert!(
            lines.contains(&mimir_ui::text("corner.every_pane_a_tab", "en")),
            "{lines:?}"
        );
    }
    let (hides, shows) = (corner::toggle_lines(true), corner::toggle_lines(false));
    assert_ne!(hides[0], shows[0]);
}

/// Fails if a text of the corner is missing in one language, or says the
/// same word for word in both (a text left untranslated).
#[test]
fn the_texts_of_the_corner_are_there_in_german_and_english() {
    for key in [
        "corner.hide_sidebar",
        "corner.show_sidebar",
        "corner.every_pane_a_tab",
        "corner.instance_about",
        "corner.test_about",
    ] {
        let (german, english) = (mimir_ui::text(key, "de"), mimir_ui::text(key, "en"));
        assert_ne!(german, key, "German is missing: {key}");
        assert_ne!(english, key, "English is missing: {key}");
        assert_ne!(german, english, "{key} is the same in both languages");
    }
    // The word on the plate is short in both: it has to stand whole in the
    // narrowest corner.
    for locale in ["de", "en"] {
        let word = mimir_ui::text("corner.test_mode", locale);
        assert_ne!(word, "corner.test_mode", "{locale}");
        assert!(word.chars().count() <= 4, "{locale}: {word}");
    }
}

/// Fails if the control or the mark of the corner stands for anything else
/// than the key of the sidebar and its two tools, or the lamp for anything
/// else than the lamp of the sidebar.
#[test]
fn the_corner_does_what_the_key_and_the_tools_of_the_sidebar_do() {
    let on_the_list = |id: &str| {
        triggers::by_id(id)
            .unwrap_or_else(|| panic!("{id} is not on the list of triggers"))
            .parity
    };
    let key = on_the_list("workspace::ToggleSidebar");
    assert!(
        matches!(key, Parity::Tools(names) if names == ["show_sidebar", "hide_sidebar"]),
        "{key:?}"
    );
    for shows in [true, false] {
        assert_eq!(on_the_list(triggers::corner_sidebar(shows)), key, "{shows}");
    }
    assert_ne!(
        triggers::corner_sidebar(true),
        triggers::corner_sidebar(false)
    );
    let lamp_of_the_sidebar = triggers::sidebar_event(&SidebarEvent::InboxRequested);
    assert_eq!(
        on_the_list(triggers::corner_lamp()),
        on_the_list(lamp_of_the_sidebar)
    );
    assert!(matches!(
        on_the_list(triggers::corner_lamp()),
        Parity::Tools(names) if names == ["show_inbox"]
    ));
}

/// While the sidebar is away every pane has a tab. Fails if the tab of a
/// pane without an agent loses a mark its line in the sidebar has, says
/// anything of an agent, or needs more room than the narrowest slot for
/// what is never cut.
#[test]
fn the_tab_of_a_pane_without_an_agent_is_its_line_with_the_same_marks() {
    let shell = AgentRow {
        agent: None,
        minimized: true,
        tags: vec![
            tags::unasked_tag(),
            tags::server_tag(),
            tags::isolated_tag(),
        ],
        ..row(4, "build", None)
    };
    let tab = AgentTab::of(&shell, None, false, false);
    assert_eq!(tab.row, shell);
    assert!(tab.isolated, "isolated");
    assert!(tab.unasked.is_some(), "an AI runs commands unasked");
    assert!(!tab.waits() && !tab.looks_guessed());
    assert!(least_needed(&tab) <= TAB_LEAST);

    let lines = hover_lines(&tab);
    assert_eq!(lines[0], "build");
    // In words, whole: what has no sign in a tab as well.
    assert!(lines.contains(&tags::server_tag().text), "{lines:?}");
    assert!(lines.contains(&mimir_ui::text("tag.isolated_about", "en")));
    assert!(lines.contains(&tags::unasked_tag().text), "{lines:?}");
    assert!(lines.contains(&mimir_ui::text("agent_tabs.hover_minimized", "en")));
    // Nothing of an agent where there is none.
    for agent in [AgentKind::ClaudeCode, AgentKind::OpenCode] {
        assert!(
            !lines.iter().any(|line| line.contains(agent.name())),
            "{lines:?}"
        );
    }
}
