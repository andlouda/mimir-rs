//! The page "Hooks" in German, at the largest text size, in the room a
//! small laptop screen split in two leaves beside the sidebar.
//!
//! The language of the interface is one for the whole process, so this
//! file is a program of its own and every test in it runs in German. Do
//! not add a test here that wants English.

use gpui::{px, size, Bounds, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::{
    HookSenderKind, HostHookEntry, HostHooks, HostHooksForward, HostHooksProblem, HostSettingsFile,
};
use mimir_ui::hooks_page::{self, HooksPage, HooksSetup, HostView};
use mimir_ui::theme::{self, TextSize, SIDEBAR_WIDTH, TEXT_SIZE};

/// 640 pixels less the sidebar: 454 at the time of writing.
const ROOM: f32 = 640. - SIDEBAR_WIDTH;

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

/// A host whose switch is on and whose forwarding failed: the longest
/// sentence of the state row, and every row of the host and its file.
fn host() -> HostView {
    let hooks = HostHooks {
        profile: "p-vm".into(),
        switched_on: true,
        declined: false,
        connected: true,
        active: false,
        forward: HostHooksForward::Failed {
            problem: HostHooksProblem::DirectoryUnsafe,
        },
        sender: Some(HookSenderKind::Python3),
        dropped: 3,
        lines: Default::default(),
        forwards_agent: false,
    };
    let mut view = HostView::new("agent-vm".into(), hooks);
    view.file = Some(HostSettingsFile {
        profile: "p-vm".into(),
        path: "/home/dev/.claude/settings.json".into(),
        exists: false,
        problem: None,
        read_only: None,
        hooks: None,
        entries: vec![
            HostHookEntry {
                event: "Stop".into(),
                matcher: None,
                on: false,
            },
            HostHookEntry {
                event: "Notification".into(),
                matcher: Some("permission_prompt".into()),
                on: false,
            },
        ],
        claude_found: true,
    });
    view
}

/// At 454 pixels, size 20, in German: no value of a row of the host
/// stands as a narrow strip beside its name. A value is beside its name
/// only with room for 32 cells; else it stands under the name, and no
/// value is narrower than 16 cells or runs past the right edge.
#[gpui::test]
fn the_values_of_a_host_go_under_their_names_where_they_would_be_squeezed(cx: &mut TestAppContext) {
    rust_i18n::set_locale("de");
    cx.update(hooks_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| HooksPage::new(HooksSetup::default(), cx));
    page.update(cx, |page, cx| page.set_hosts(vec![host()], cx));
    let text_size = TextSize::from_pixels(20).expect("a step");
    cx.update(|window, _| theme::apply_text_size(text_size, window));
    cx.simulate_resize(size(px(ROOM), px(6000.)));
    cx.run_until_parked();
    let scale = cx.update(|window, _| theme::scale(window));
    let cell = 0.6 * TEXT_SIZE * scale;
    let section = bounds_if_any(cx, "hooks-host-0-section").expect("the section");
    for part in [
        "state",
        "switch",
        "connection",
        "forward",
        "sender",
        "dropped",
        "three",
        "record-level",
        "file",
        "file-state",
        "claude",
        "summary",
    ] {
        let selector = format!("hooks-host-0-{part}");
        let value = bounds_if_any(cx, &selector).unwrap_or_else(|| panic!("no {selector}"));
        assert!(
            value.right() <= px(ROOM) + px(0.5),
            "{selector} runs past the edge: {value:?}"
        );
        let width = f32::from(value.size.width);
        assert!(
            width >= 16. * cell - 0.5,
            "{selector} is a strip: {value:?}"
        );
        let under = value.left() <= section.left() + px(0.5);
        assert!(
            under || width >= 32. * cell - 0.5,
            "{selector} is squeezed beside its name: {value:?}"
        );
    }
}
