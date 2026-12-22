//! The text size (docs/SPEC.md, "Schriftgröße"): every measure follows it,
//! rows of chrome and the cells of the terminal stay whole pixels, nothing
//! overlaps at a larger size, the panes tell the core their new size, and
//! back at the default everything is where it was.
//!
//! Where things are comes from where the window says they are, never from
//! fixed pixel values; only the rule of the size itself is written out.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::rc::Rc;

use gpui::{px, Bounds, Entity, Focusable, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_core::access::{Carried, Refusal};
use mimir_proto::control::{Change, RefusalCode, Tool, TEXT_SIZES};
use mimir_proto::{Event, PaneId, Request, Response};
use mimir_ui::client::CoreClient;
use mimir_ui::settings_page::{self, SettingsInfo, SettingsPage, SettingsPageEvent, TextSizeKept};
use mimir_ui::startup::{Persistence, Settings};
use mimir_ui::terminal::Geometry;
use mimir_ui::theme::{raster, TextSize, ROW_HEIGHT, TEXT_LINE};
use mimir_ui::workspace::{
    self, Ask, FirstPanes, HeaderButton, OpenSettings, SplitRight, Workspace,
};

/// A core that opens every pane it is asked for and says "done" to the
/// rest, and keeps what it was asked.
#[derive(Default)]
struct Core {
    requests: RefCell<Vec<Request>>,
    opened: Cell<u64>,
}

impl CoreClient for Core {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        let response = match &request {
            Request::OpenPane { .. } => {
                self.opened.set(self.opened.get() + 1);
                Response::PaneOpened {
                    pane: PaneId(self.opened.get()),
                }
            }
            // An agent in every pane, so that every header has all its
            // buttons, the action for the agent panel too.
            Request::Agents {} => Response::Agents {
                agents: (1..=self.opened.get())
                    .map(|pane| mimir_proto::PaneAgent {
                        pane: PaneId(pane),
                        kind: mimir_proto::AgentKind::ClaudeCode,
                        directory: None,
                        state: mimir_proto::AgentState::Working,
                        running: None,
                        from_hooks: false,
                        subagents: 0,
                        waits_for: None,
                    })
                    .collect(),
            },
            _ => Response::Done,
        };
        self.requests.borrow_mut().push(request);
        Box::pin(std::future::ready(response))
    }
}

impl Core {
    /// What a pane told the core about its size so far: columns, rows and
    /// the size of a cell.
    fn resizes(&self, of: u64) -> Vec<(u16, u16, u16, u16)> {
        self.requests
            .borrow()
            .iter()
            .filter_map(|request| match request {
                Request::Resize {
                    pane,
                    columns,
                    rows,
                    cell_width,
                    cell_height,
                } if *pane == PaneId(of) => Some((*columns, *rows, *cell_width, *cell_height)),
                _ => None,
            })
            .collect()
    }
}

struct Setup<'a> {
    core: Rc<Core>,
    workspace: Entity<Workspace>,
    cx: &'a mut VisualTestContext,
}

/// Everything about a pane that its place in the window decides.
#[derive(Debug, Clone, PartialEq)]
struct PanePicture {
    pane: Bounds<Pixels>,
    header: Bounds<Pixels>,
    buttons: Vec<Option<Bounds<Pixels>>>,
    grid: Geometry,
    fitting: (u16, u16),
}

/// Everything the text size changes in a window with two panes.
#[derive(Debug, Clone, PartialEq)]
struct Picture {
    panes: Vec<PanePicture>,
    brand: Bounds<Pixels>,
    lamp: Bounds<Pixels>,
    foot: Bounds<Pixels>,
}

const BUTTONS: [HeaderButton; 6] = [
    HeaderButton::AgentPanel,
    HeaderButton::SplitRight,
    HeaderButton::SplitDown,
    HeaderButton::Zoom,
    HeaderButton::Minimize,
    HeaderButton::Close,
];

impl Setup<'_> {
    fn announce(&mut self, pane: u64) {
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.handle_event(
                Event::PaneOpened {
                    pane: PaneId(pane),
                    columns: 80,
                    rows: 24,
                },
                window,
                cx,
            )
        });
        self.cx.run_until_parked();
    }

    fn set_text_size(&mut self, size: TextSize) {
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.set_text_size(size, window, cx)
        });
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, name: &str) -> Bounds<Pixels> {
        let selector: &'static str = Box::leak(name.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{name} was not painted"))
    }

    fn pane(&mut self, pane: u64) -> PanePicture {
        let id = PaneId(pane);
        let (bounds, header, buttons) = self.workspace.read_with(self.cx, |workspace, _| {
            (
                workspace.pane_bounds(id).expect("the pane was painted"),
                workspace.header_bounds(id).expect("the pane was painted"),
                BUTTONS
                    .iter()
                    .map(|button| workspace.header_button_bounds(id, *button))
                    .collect(),
            )
        });
        let (grid, fitting) = self.workspace.read_with(self.cx, |workspace, cx| {
            let view = workspace.pane_view(id).expect("the pane is there").read(cx);
            (
                view.geometry().expect("the pane was painted"),
                view.fitting_size().expect("the pane was laid out"),
            )
        });
        PanePicture {
            pane: bounds,
            header,
            buttons,
            grid,
            fitting,
        }
    }

    fn picture(&mut self) -> Picture {
        Picture {
            panes: vec![self.pane(1), self.pane(2)],
            brand: self.bounds("sidebar-brand"),
            lamp: self.bounds("sidebar-lamp"),
            foot: self.bounds("sidebar-foot"),
        }
    }
}

/// Panes 1 and 2 side by side, the sidebar beside them.
fn open_two(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(Core::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::new(client, FirstPanes::Plain, window, cx));
    cx.run_until_parked();
    let mut setup = Setup {
        core,
        workspace,
        cx,
    };
    setup.announce(1);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    // The next round finds an agent in both panes.
    setup
        .cx
        .executor()
        .advance_clock(mimir_ui::workspace::AGENTS_EVERY + std::time::Duration::from_millis(50));
    setup.cx.run_until_parked();
    let has_action = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.has_agent_action(PaneId(1)) && workspace.has_agent_action(PaneId(2))
    });
    assert!(has_action, "every header has all its buttons");
    setup
}

fn size(pixels: u32) -> TextSize {
    TextSize::from_pixels(pixels).expect("a step")
}

/// Whether the first rectangle lies in the second, but for rounding to
/// device pixels.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() >= outer.left() - slack
        && inner.right() <= outer.right() + slack
        && inner.top() >= outer.top() - slack
        && inner.bottom() <= outer.bottom() + slack
}

fn whole(length: Pixels) -> bool {
    let length = f32::from(length);
    length == length.round()
}

/// What has to hold at every text size: rows of chrome as high as the
/// size says and in whole pixels, nothing over anything else, and a grid
/// of whole cells.
fn assert_laid_out(picture: &Picture, size: TextSize) {
    let scale = size.scale();
    let row = raster(ROW_HEIGHT, scale);
    for (index, pane) in picture.panes.iter().enumerate() {
        // The header is a row of chrome across the top of the pane.
        assert_eq!(pane.header.size.height, row, "pane {index}: {pane:?}");
        assert!(inside(pane.header, pane.pane), "pane {index}: {pane:?}");
        // Its buttons lie in it, side by side.
        let shown: Vec<Bounds<Pixels>> = pane.buttons.iter().flatten().copied().collect();
        assert!(!shown.is_empty(), "pane {index}: no button has room");
        for button in &shown {
            assert!(inside(*button, pane.header), "pane {index}: {button:?}");
        }
        for pair in shown.windows(2) {
            assert!(pair[0].right() <= pair[1].left() + px(0.5), "{pair:?}");
        }
        // The grid starts under the header and fills the rest of the pane.
        let grid = pane.grid.bounds;
        assert!(
            (f32::from(grid.top()) - f32::from(pane.header.bottom())).abs() < 1.,
            "pane {index}: the grid {grid:?} under the header {:?}",
            pane.header
        );
        assert!(inside(grid, pane.pane), "pane {index}: {grid:?}");
        // A row of the terminal is whole pixels high, as the size says.
        assert!(whole(pane.grid.line_height), "{:?}", pane.grid);
        assert_eq!(pane.grid.line_height, raster(TEXT_LINE, scale));
        // As many whole cells as fit, and no more.
        let (columns, rows) = pane.fitting;
        let cell_width = f32::from(pane.grid.cell_width);
        let line = f32::from(pane.grid.line_height);
        assert!(columns as f32 * cell_width <= f32::from(grid.size.width) + 0.01);
        assert!((columns + 1) as f32 * cell_width > f32::from(grid.size.width));
        assert!(rows as f32 * line <= f32::from(grid.size.height) + 0.01);
    }
    // The first row of the sidebar is as high as the header beside it, and
    // the rows of the sidebar stand one under the other.
    assert_eq!(picture.brand.size.height, row, "{:?}", picture.brand);
    assert!(picture.brand.bottom() <= picture.lamp.top() + px(0.5));
    assert!(picture.lamp.bottom() <= picture.foot.top() + px(0.5));
    assert!(
        picture.lamp.size.height >= row - px(0.5),
        "{:?}",
        picture.lamp
    );
}

#[gpui::test]
fn the_headers_and_the_grid_follow_the_text_size_and_come_back_exactly(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let before = setup.picture();
    assert_laid_out(&before, TextSize::DEFAULT);
    // At the default, the measures are those of the theme to the pixel.
    assert_eq!(before.panes[0].header.size.height, px(ROW_HEIGHT));
    assert_eq!(before.panes[0].grid.line_height, px(TEXT_LINE));

    setup.set_text_size(size(18));
    let larger = setup.picture();
    assert_laid_out(&larger, size(18));
    // round(24 × 18 / 14) and round(18 × 18 / 14).
    assert_eq!(larger.panes[0].header.size.height, px(31.));
    assert_eq!(larger.panes[0].grid.line_height, px(23.));
    for (small, large) in before.panes.iter().zip(&larger.panes) {
        assert!(large.grid.cell_width > small.grid.cell_width);
        assert!(large.fitting.0 < small.fitting.0, "{large:?}");
        assert!(large.fitting.1 < small.fitting.1, "{large:?}");
    }
    // The panes share what the sidebar leaves: its width at first follows
    // the text size (docs/SPEC.md, "Sidebar", "Breite"), and the panes
    // lose what it gains, nothing more.
    let shared = |picture: &Picture| {
        picture
            .panes
            .iter()
            .map(|pane| f32::from(pane.pane.size.width))
            .sum::<f32>()
    };
    let gained = mimir_ui::theme::SIDEBAR_WIDTH * (18. / 14. - 1.);
    assert!(
        (shared(&before) - shared(&larger) - gained).abs() <= 2.,
        "{} -> {}",
        shared(&before),
        shared(&larger)
    );

    setup.set_text_size(TextSize::DEFAULT);
    assert_eq!(
        setup.picture(),
        before,
        "back at the default, all is as it was"
    );
}

#[gpui::test]
fn every_step_lays_the_window_out_without_overlap(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    for step in TextSize::STEPS {
        setup.set_text_size(step);
        let picture = setup.picture();
        assert_laid_out(&picture, step);
    }
}

#[gpui::test]
fn a_pane_tells_the_core_its_new_size_when_the_text_size_changes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let first = *setup.core.resizes(1).last().expect("a first resize");

    setup.set_text_size(size(18));

    let after = *setup.core.resizes(1).last().expect("a resize");
    let picture = setup.pane(1);
    assert_ne!(after, first, "the pane told the core about the new size");
    assert_eq!((after.0, after.1), picture.fitting);
    assert_eq!(after.3, 23, "the cell is as high as a row at 18 pixels");
    assert!(after.2 > first.2, "and wider: {after:?}, {first:?}");

    // A size that is chosen again tells the core nothing new.
    let told = setup.core.resizes(1).len();
    setup.set_text_size(size(18));
    assert_eq!(setup.core.resizes(1).len(), told);

    setup.set_text_size(TextSize::DEFAULT);
    assert_eq!(*setup.core.resizes(1).last().unwrap(), first);
}

#[gpui::test]
fn the_window_is_drawn_at_the_rem_size_of_the_text_size(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let rem = |setup: &mut Setup| setup.cx.update(|window, _| window.rem_size());
    // GPUI's own at the default: nothing is scaled.
    assert_eq!(rem(&mut setup), px(16.));
    for step in TextSize::STEPS {
        setup.set_text_size(step);
        assert_eq!(rem(&mut setup), step.rem_size());
        let scale = setup.cx.update(|window, _| mimir_ui::theme::scale(window));
        assert!((scale - step.scale()).abs() < 1e-6, "{step:?}: {scale}");
    }
}

/// The settings page as the workspace shows it, with its settings file.
fn open_settings<'a>(cx: &'a mut TestAppContext, file: &Path, refused: bool) -> Setup<'a> {
    let setup = open_two(cx);
    let file = file.to_owned();
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.keep_text_size_in(Some(file), refused)
    });
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    setup
}

fn settings_page(setup: &mut Setup) -> Entity<SettingsPage> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .settings_page()
            .expect("the settings are shown")
            .clone()
    })
}

fn chosen_on_page(setup: &mut Setup) -> (TextSize, TextSizeKept) {
    let page = settings_page(setup);
    page.read_with(setup.cx, |page, _| {
        (page.text_size(), page.text_size_kept().clone())
    })
}

/// The button whose bar says that it is the chosen one.
fn marked(setup: &mut Setup) -> Vec<u32> {
    let bar = setup.bounds("settings-text-size-chosen");
    let mut marked = Vec::new();
    for step in TextSize::STEPS {
        let pixels = u32::from(step);
        let button = setup.bounds(&format!("settings-text-size-{pixels}"));
        if inside(bar, button) {
            marked.push(pixels);
        }
    }
    marked
}

#[gpui::test]
fn the_settings_page_has_a_button_for_each_step_in_its_band(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("settings.json");
    let mut setup = open_settings(cx, &file, false);

    let band = setup.bounds("settings-band");
    let back = setup.bounds("settings-back");
    let mut left = None;
    for step in TextSize::STEPS {
        let button = setup.bounds(&format!("settings-text-size-{}", step.pixels()));
        assert!(inside(button, band), "{step:?}: {button:?} in {band:?}");
        assert_eq!(button.size.height, px(ROW_HEIGHT), "{button:?}");
        // From the smallest to the largest, and all before the way back.
        if let Some(left) = left {
            assert!(button.left() > left, "{step:?}");
        }
        left = Some(button.left());
        assert!(button.right() <= back.left(), "{button:?}, {back:?}");
    }
    // The chosen one is told by its bar, which only it has.
    assert_eq!(marked(&mut setup), [14]);
}

#[gpui::test]
fn a_click_on_a_step_applies_it_at_once_and_writes_the_settings_file(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("settings.json");
    std::fs::write(&file, r#"{"persistence": "none"}"#).unwrap();
    let mut setup = open_settings(cx, &file, false);

    let button = setup.bounds("settings-text-size-18");
    setup.cx.simulate_click(button.center(), Modifiers::none());
    setup.cx.run_until_parked();

    let workspace_size = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.text_size());
    assert_eq!(workspace_size, size(18));
    assert_eq!(
        setup.cx.update(|window, _| window.rem_size()),
        size(18).rem_size()
    );
    assert_eq!(chosen_on_page(&mut setup), (size(18), TextSizeKept::InFile));
    assert_eq!(marked(&mut setup), [18]);
    // The page itself is drawn at the new size: its buttons are rows of it.
    let button = setup.bounds("settings-text-size-18");
    assert!(
        (f32::from(button.size.height) - ROW_HEIGHT * size(18).scale()).abs() < 1.,
        "{button:?}"
    );
    assert_eq!(
        Settings::load(&file),
        Ok(Settings {
            persistence: Persistence::None,
            text_size: size(18),
            ..Settings::default()
        })
    );
    let left: Vec<_> = std::fs::read_dir(directory.path()).unwrap().collect();
    assert_eq!(left.len(), 1, "nothing beside the file");
}

#[gpui::test]
fn the_keyboard_reaches_the_steps_and_the_arrows_choose(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("settings.json");
    let mut setup = open_settings(cx, &file, false);
    let page = settings_page(&mut setup);
    let page_has_keyboard = |setup: &mut Setup| {
        setup
            .cx
            .update(|window, cx| page.focus_handle(cx).is_focused(window))
    };
    assert!(page_has_keyboard(&mut setup), "the page has the keyboard");

    // On the page itself the arrows choose nothing.
    setup.cx.simulate_keystrokes("right");
    assert_eq!(chosen_on_page(&mut setup).0, TextSize::DEFAULT);

    // Tab takes the keyboard to the steps.
    setup.cx.simulate_keystrokes("tab");
    assert!(!page_has_keyboard(&mut setup));
    setup.cx.simulate_keystrokes("right");
    assert_eq!(chosen_on_page(&mut setup).0, size(16));
    setup.cx.simulate_keystrokes("right right right");
    assert_eq!(
        chosen_on_page(&mut setup).0,
        size(20),
        "no step past the last"
    );
    setup
        .cx
        .simulate_keystrokes("left left left left left left");
    assert_eq!(
        chosen_on_page(&mut setup).0,
        size(12),
        "no step before the first"
    );
    assert_eq!(
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.text_size()),
        size(12)
    );
    assert_eq!(Settings::load(&file).unwrap().text_size, size(12));

    // And back to the page.
    setup.cx.simulate_keystrokes("tab");
    assert!(page_has_keyboard(&mut setup));
}

#[gpui::test]
fn a_settings_file_that_was_invalid_at_the_start_is_not_written(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("settings.json");
    let content = r#"{"rendering": "fast"}"#;
    std::fs::write(&file, content).unwrap();
    let mut setup = open_settings(cx, &file, true);
    assert_eq!(
        chosen_on_page(&mut setup),
        (TextSize::DEFAULT, TextSizeKept::FileInvalid)
    );

    let button = setup.bounds("settings-text-size-16");
    setup.cx.simulate_click(button.center(), Modifiers::none());
    setup.cx.run_until_parked();

    // It applies for this run, and the page says why it is not kept.
    assert_eq!(
        chosen_on_page(&mut setup),
        (size(16), TextSizeKept::FileInvalid)
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), content);
    let note = setup.bounds("settings-text-size-note");
    assert!(note.size.height > px(0.));
}

#[gpui::test]
fn a_settings_file_that_cannot_be_written_leaves_the_choice_for_this_run(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    // A directory where the file would be: it cannot be read as settings
    // and is not replaced.
    let file = directory.path().join("settings.json");
    std::fs::create_dir(&file).unwrap();
    let mut setup = open_settings(cx, &file, false);

    let button = setup.bounds("settings-text-size-20");
    setup.cx.simulate_click(button.center(), Modifiers::none());
    setup.cx.run_until_parked();

    let (chosen, kept) = chosen_on_page(&mut setup);
    assert_eq!(chosen, size(20));
    assert!(matches!(kept, TextSizeKept::NotWritten(_)), "{kept:?}");
    assert!(file.is_dir());
}

#[gpui::test]
fn the_page_alone_says_which_step_was_chosen(cx: &mut TestAppContext) {
    cx.update(settings_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| SettingsPage::new(SettingsInfo::default(), cx));
    let events = Rc::new(RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &SettingsPageEvent, _| {
            events.borrow_mut().push(*event)
        })
        .detach();
    });
    cx.run_until_parked();

    // The size that is shown is no choice.
    let fourteen = cx.debug_bounds("settings-text-size-14").unwrap();
    cx.simulate_click(fourteen.center(), Modifiers::none());
    assert_eq!(*events.borrow(), []);

    let twelve = cx.debug_bounds("settings-text-size-12").unwrap();
    cx.simulate_click(twelve.center(), Modifiers::none());
    assert_eq!(
        *events.borrow(),
        [SettingsPageEvent::TextSizeChosen(size(12))]
    );
    assert_eq!(page.read_with(cx, |page, _| page.text_size()), size(12));
    // Alone, the page draws nothing larger: that is its owner's to do.
    let bar = cx.debug_bounds("settings-text-size-chosen").unwrap();
    let twelve = cx.debug_bounds("settings-text-size-12").unwrap();
    assert!(inside(bar, twelve));
}

// The tool of the control interface for the text size.

/// Lets the window carry out a tool of a client, as the gate hands it on
/// once it has passed every check.
fn carry(setup: &mut Setup, tool: Tool) -> Result<Carried, Refusal> {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    answer.try_recv().expect("the window answered")
}

#[test]
fn the_steps_are_the_text_sizes_the_control_interface_takes() {
    let steps: Vec<u32> = TextSize::STEPS
        .iter()
        .map(|&step| u32::from(step))
        .collect();
    assert_eq!(steps, TEXT_SIZES);
}

#[gpui::test]
fn the_tool_sets_the_text_size_as_the_button_does_and_writes_the_settings_file(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("settings.json");
    std::fs::write(&file, r#"{"persistence": "none"}"#).unwrap();
    let mut setup = open_settings(cx, &file, false);

    // First the button, for what the tool is to do alike.
    let button = setup.bounds("settings-text-size-16");
    setup.cx.simulate_click(button.center(), Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(chosen_on_page(&mut setup), (size(16), TextSizeKept::InFile));
    assert_eq!(Settings::load(&file).unwrap().text_size, size(16));

    let carried = carry(&mut setup, Tool::SetTextSize { size: 18 });

    assert_eq!(carried, Ok(Carried::Changed(Change::TextSize { size: 18 })));
    let workspace_size = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.text_size());
    assert_eq!(workspace_size, size(18));
    assert_eq!(
        setup.cx.update(|window, _| window.rem_size()),
        size(18).rem_size()
    );
    assert_eq!(chosen_on_page(&mut setup), (size(18), TextSizeKept::InFile));
    assert_eq!(marked(&mut setup), [18]);
    assert_eq!(
        Settings::load(&file),
        Ok(Settings {
            persistence: Persistence::None,
            text_size: size(18),
            ..Settings::default()
        })
    );
    let left: Vec<_> = std::fs::read_dir(directory.path()).unwrap().collect();
    assert_eq!(left.len(), 1, "nothing beside the file");
    // The window says that a client did it, and to which size.
    let notice = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("18"), "{notice}");
}

#[gpui::test]
fn the_tool_does_not_write_a_settings_file_that_was_invalid_at_the_start(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("settings.json");
    let content = r#"{"rendering": "fast"}"#;
    std::fs::write(&file, content).unwrap();
    let mut setup = open_settings(cx, &file, true);

    let carried = carry(&mut setup, Tool::SetTextSize { size: 20 });

    // It applies for this run, as the button would, and the file stays.
    assert_eq!(carried, Ok(Carried::Changed(Change::TextSize { size: 20 })));
    assert_eq!(
        chosen_on_page(&mut setup),
        (size(20), TextSizeKept::FileInvalid)
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), content);
}

#[gpui::test]
fn a_number_that_is_no_text_size_changes_nothing_in_the_window(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("settings.json");
    let content = r#"{"persistence": "none"}"#;
    std::fs::write(&file, content).unwrap();
    let mut setup = open_settings(cx, &file, false);

    for number in [0, 13, 15, 21, 4096] {
        let carried = carry(&mut setup, Tool::SetTextSize { size: number });
        assert!(
            matches!(&carried, Err(refusal) if refusal.code == RefusalCode::Invalid),
            "{number}: {carried:?}"
        );
    }

    assert_eq!(
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.text_size()),
        TextSize::DEFAULT
    );
    assert_eq!(
        chosen_on_page(&mut setup),
        (TextSize::DEFAULT, TextSizeKept::InFile)
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), content);
}

/// The settings page as the workspace shows it, with the settings kept as
/// entries in a store.
fn open_settings_in_entries<'a>(
    cx: &'a mut TestAppContext,
    entries: mimir_ui::settings_entries::SettingsEntries,
) -> Setup<'a> {
    let setup = open_two(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.keep_text_size_in_entries(entries)
    });
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    setup
}

#[gpui::test]
fn a_click_on_a_step_keeps_it_as_the_setting_text_size_and_touches_no_file(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let store = std::sync::Arc::new(mimir_core::store::Store::open(&data).unwrap());
    let entries = mimir_ui::settings_entries::SettingsEntries::new(store);
    let mut setup = open_settings_in_entries(cx, entries.clone());
    assert_eq!(
        chosen_on_page(&mut setup),
        (TextSize::DEFAULT, TextSizeKept::InEntry)
    );

    let button = setup.bounds("settings-text-size-18");
    setup.cx.simulate_click(button.center(), Modifiers::none());
    setup.cx.run_until_parked();

    assert_eq!(
        chosen_on_page(&mut setup),
        (size(18), TextSizeKept::InEntry)
    );
    let (kept, refused) = entries.load().unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(kept.text_size, size(18));
    // Nothing but the store: no settings file is made beside it.
    let names: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    assert_eq!(names, ["data"]);
}
