//! The columns of a page (`docs/SPEC.md`, "Seiten statt Dialoge";
//! `docs/UI-SEITEN.md`, "Die Spalten einer Seite"), looked at on every page
//! that has something at its right: the list of the sections, the rail with
//! the notes, or both.
//!
//! What the owner saw on the page "AI" (31 December 2026): the column at the
//! right started almost in the middle of the page and ended right after it.
//! The columns followed the content at once, and whatever the window had
//! beyond them stayed empty at their right. The rule since: a side column
//! ends at the right edge of the page, the content takes what it leaves up
//! to its measure, and below the width of its step the column is not there
//! at all.
//!
//! Each page is opened alone in a window, so the window is as wide as the
//! page. Where things are comes from where the pages say their parts are,
//! never from fixed pixel values.

use gpui::{px, size, Bounds, Pixels, TestAppContext, VisualTestContext};
use mimir_ui::ai_page::{self, AiPage, AiState};
use mimir_ui::audit_page::{self, AuditPage, AuditState};
use mimir_ui::hooks_page::{self, HooksPage, HooksSetup};
use mimir_ui::overview_page::{self, OverviewPage, OverviewRows, OverviewView};
use mimir_ui::page::{MAIN_MAX_WIDTH, WIDE_FROM};
use mimir_ui::page_layout::columns::{SideWidth, MAIN_LEAST, RAIL, SECTIONS};
use mimir_ui::page_layout::{CONTENT_WIDTH, SECTIONS_FROM};
use mimir_ui::record_page::{self, RecordFor, RecordPage, RecordState};
use mimir_ui::sessions_page::{self, Machine, SessionsPage};
use mimir_ui::settings_page::{self, SettingsInfo, SettingsPage};
use mimir_ui::ssh_page::{self, SshPage};
use mimir_ui::theme::{self, TextSize, PAD};
use mimir_ui::vault_page::{self, VaultPage, VaultView};

/// How high the window is. The columns run from the band to its bottom.
const HEIGHT: f32 = 1000.;
/// The most a page of text and switches gets wide, its edges included, as
/// the pages "AI" and "Settings" say it.
const TEXT_MEASURE: f32 = CONTENT_WIDTH + 4. * PAD;

/// A column at the right of a page.
struct Side {
    /// What the page calls it.
    name: &'static str,
    width: SideWidth,
    /// From this width of the page on it stands beside the content.
    from: f32,
    /// Whether the page paints something of this name under its content
    /// where the column has no room (the page "SSH" names its notes the
    /// same in the rail and below).
    below: bool,
}

/// A page and its columns, from the left to the right.
struct Page {
    room: &'static str,
    main: &'static str,
    /// The most its main part gets wide.
    measure: f32,
    sides: &'static [Side],
}

const fn rail(name: &'static str) -> Side {
    Side {
        name,
        width: RAIL,
        from: WIDE_FROM,
        below: false,
    }
}

const AI: Page = Page {
    room: "ai-page",
    main: "ai-main",
    measure: TEXT_MEASURE,
    sides: &[Side {
        name: "ai-sections",
        width: SECTIONS,
        from: SECTIONS_FROM,
        below: false,
    }],
};

const SETTINGS: Page = Page {
    room: "settings-page",
    main: "settings-main",
    measure: TEXT_MEASURE,
    sides: &[
        Side {
            name: "settings-sections",
            width: SECTIONS,
            from: SECTIONS_FROM,
            below: false,
        },
        rail("settings-rail"),
    ],
};

const HOOKS: Page = Page {
    room: "hooks-page",
    main: "hooks-main",
    measure: MAIN_MAX_WIDTH,
    sides: &[rail("hooks-rail")],
};

const SSH: Page = Page {
    room: "ssh-page",
    main: "ssh-main",
    measure: MAIN_MAX_WIDTH,
    sides: &[Side {
        name: "ssh-notes",
        width: RAIL,
        from: WIDE_FROM,
        below: true,
    }],
};

const VAULT: Page = Page {
    room: "vault-page",
    main: "vault-main",
    measure: MAIN_MAX_WIDTH,
    sides: &[rail("vault-rail")],
};

const LOG: Page = Page {
    room: "audit-page",
    main: "audit-main",
    measure: MAIN_MAX_WIDTH,
    sides: &[rail("audit-rail")],
};

const RECORD: Page = Page {
    room: "record-page",
    main: "record-main",
    measure: MAIN_MAX_WIDTH,
    sides: &[rail("record-rail")],
};

const SESSIONS: Page = Page {
    room: "sessions-page",
    main: "sessions-main",
    measure: MAIN_MAX_WIDTH,
    sides: &[rail("sessions-rail")],
};

const OVERVIEW: Page = Page {
    room: "overview-page",
    main: "overview-main",
    measure: MAIN_MAX_WIDTH,
    sides: &[rail("overview-rail")],
};

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} is not painted"))
}

/// The widths a page is looked at in, at this scale of the text: a narrow
/// window, then for each of its columns one pixel under the width of its
/// step, that width, and some more; then the wide windows, up to one far
/// wider than everything on the page.
fn widths(page: &Page, scale: f32) -> Vec<f32> {
    let mut widths = vec![640.];
    for side in page.sides {
        let from = side.from * scale;
        widths.extend([from - 1., from, from + 150.]);
    }
    widths.extend([1920., 2560., 3. * WIDE_FROM * scale]);
    widths
}

/// The rule, in a page of this width. `slack` is what rounding may take:
/// half a pixel a part at the default size of the text, and the hairline a
/// page may draw between its columns as an element of its own.
fn check(cx: &mut VisualTestContext, page: &Page, width: f32, scale: f32, slack: f32) {
    cx.simulate_resize(size(px(width), px(HEIGHT)));
    cx.run_until_parked();
    let at = format!("{} at {width}, scale {scale}", page.room);
    let near = |one: Pixels, other: Pixels| (f32::from(one) - f32::from(other)).abs() <= slack;
    let room = bounds(cx, page.room);
    let main = bounds(cx, page.main);
    assert!(near(room.size.width, px(width)), "{at}: the page {room:?}");
    // The content starts at the left edge and keeps to its measure.
    assert!(near(main.left(), room.left()), "{at}: {main:?} in {room:?}");
    let measure = page.measure * scale;
    assert!(
        f32::from(main.size.width) <= measure + slack,
        "{at}: the content {main:?} is wider than its measure {measure}"
    );

    let mut beside: Vec<(&Side, Bounds<Pixels>)> = Vec::new();
    for side in page.sides {
        let has_room = width >= side.from * scale;
        match cx.debug_bounds(side.name) {
            Some(column) if has_room => beside.push((side, column)),
            // No room for the column: what is painted under this name is
            // under the content, inside the main part, and squeezes nothing.
            Some(under) => {
                assert!(side.below, "{at}: {} is there: {under:?}", side.name);
                assert!(
                    under.left() >= main.left() - px(slack)
                        && under.right() <= main.right() + px(slack),
                    "{at}: {} {under:?} is not under the content {main:?}",
                    side.name
                );
            }
            None => assert!(!has_room, "{at}: {} is missing", side.name),
        }
    }
    if beside.is_empty() {
        // Nothing beside it: the content has the page, up to its measure.
        let alone = width.min(measure);
        assert!(near(main.size.width, px(alone)), "{at}: {main:?}");
        return;
    }

    // Each column starts where the content or the column before it ends, or
    // further right: nothing lies over anything. Each keeps to its width
    // and runs down to the bottom of the page.
    let mut edge = main.right();
    let mut least = 0.;
    for (side, column) in &beside {
        let name = side.name;
        let wide = f32::from(column.size.width);
        assert!(
            wide >= side.width.least * scale - slack && wide <= side.width.most * scale + slack,
            "{at}: {name} is {wide} wide, not {:?}",
            side.width
        );
        assert!(
            column.left() >= edge - px(slack),
            "{at}: {name} {column:?} starts before {edge:?}"
        );
        assert!(
            near(column.bottom(), room.bottom()),
            "{at}: {name} {column:?} ends above the bottom of {room:?}"
        );
        edge = column.right();
        least += side.width.least * scale;
    }
    // What the owner saw: the last column ended in the middle of the page.
    assert!(
        near(edge, room.right()),
        "{at}: the last column ends at {edge:?}, the page at {:?}",
        room.right()
    );
    // The content is not squeezed: it has what the columns leave at their
    // least width, up to its measure, and never less than its least.
    let wide = f32::from(main.size.width);
    assert!(
        wide >= MAIN_LEAST * scale - slack,
        "{at}: the content is squeezed to {wide}"
    );
    let left = (width - least).min(measure);
    assert!(
        near(main.size.width, px(left)),
        "{at}: the content is {wide} wide, with {left} left for it"
    );
}

/// The rule at every width of [`widths`], at the default size of the text.
fn at_every_width(cx: &mut VisualTestContext, page: &Page) {
    for width in widths(page, 1.) {
        check(cx, page, width, 1., 1.5);
    }
}

/// What the owner reported. Fails when the list of the sections follows the
/// content at once and ends in the middle of a wide page.
#[gpui::test]
fn on_the_page_ai_the_list_of_the_sections_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(ai_page::init);
    let (_page, cx) = cx.add_window_view(|_window, cx| AiPage::new(AiState::default(), cx));
    at_every_width(cx, &AI);
}

/// The same at the largest text: every measure of the rule grows with it.
#[gpui::test]
fn the_columns_keep_the_rule_at_the_largest_text(cx: &mut TestAppContext) {
    cx.update(ai_page::init);
    let (_page, cx) = cx.add_window_view(|_window, cx| AiPage::new(AiState::default(), cx));
    let largest = TextSize::from_pixels(20).expect("a step");
    cx.update(|window, _| theme::apply_text_size(largest, window));
    cx.run_until_parked();
    let scale = cx.update(|window, _| theme::scale(window));
    assert!(scale > 1.4, "the text is not larger: {scale}");
    for width in widths(&AI, scale) {
        // At this size a length is rounded to whole pixels for each part.
        check(cx, &AI, width, scale, 3.);
    }
}

/// Two columns: the list of the sections, then the rail, which ends at the
/// right edge.
#[gpui::test]
fn on_the_settings_page_the_list_and_the_rail_end_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(settings_page::init);
    let (_page, cx) =
        cx.add_window_view(|_window, cx| SettingsPage::new(SettingsInfo::default(), cx));
    at_every_width(cx, &SETTINGS);
}

#[gpui::test]
fn on_the_page_hooks_the_rail_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(hooks_page::init);
    let (_page, cx) = cx.add_window_view(|_window, cx| HooksPage::new(HooksSetup::default(), cx));
    at_every_width(cx, &HOOKS);
}

#[gpui::test]
fn on_the_page_ssh_the_rail_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(ssh_page::init);
    let (_page, cx) = cx.add_window_view(|_window, cx| SshPage::new(cx));
    at_every_width(cx, &SSH);
}

#[gpui::test]
fn on_the_page_vault_the_rail_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(vault_page::init);
    let (_page, cx) =
        cx.add_window_view(|_window, cx| VaultPage::new(VaultView::default(), None, cx));
    at_every_width(cx, &VAULT);
}

#[gpui::test]
fn on_the_page_log_the_rail_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(audit_page::init);
    let (_page, cx) = cx.add_window_view(|_window, cx| AuditPage::new(AuditState::default(), cx));
    at_every_width(cx, &LOG);
}

#[gpui::test]
fn on_the_page_record_the_rail_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(record_page::init);
    let of = RecordFor::Host {
        profile: None,
        label: String::new(),
    };
    let (_page, cx) = cx.add_window_view(|_window, cx| RecordPage::new(RecordState::empty(of), cx));
    at_every_width(cx, &RECORD);
}

#[gpui::test]
fn on_the_page_sessions_the_rail_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(sessions_page::init);
    let (_page, cx) =
        cx.add_window_view(|_window, cx| SessionsPage::new(vec![Machine::this()], cx));
    at_every_width(cx, &SESSIONS);
}

#[gpui::test]
fn on_the_page_overview_the_rail_ends_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(overview_page::init);
    let (_page, cx) = cx.add_window_view(|_window, cx| {
        OverviewPage::new(OverviewView::default(), OverviewRows::default(), cx)
    });
    at_every_width(cx, &OVERVIEW);
}

/// The widths of the steps leave the content its least width beside every
/// column a step puts there. The same is checked where the rule is written,
/// when the program is built; here it is said in numbers.
#[test]
fn a_step_never_squeezes_the_content() {
    const { assert!(SECTIONS_FROM - SECTIONS.least >= MAIN_LEAST) };
    const { assert!(WIDE_FROM - RAIL.least >= MAIN_LEAST) };
    const { assert!(WIDE_FROM - RAIL.least - SECTIONS.least >= MAIN_LEAST) };
    // A column has a least and a most width, and the least is no joke.
    for side in [SECTIONS, RAIL] {
        assert!(side.least >= 200. && side.most >= side.least, "{side:?}");
    }
}
