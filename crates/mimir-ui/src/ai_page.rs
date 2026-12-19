//! The page about AI in Mimir, shown in the place of the panes.
//!
//! It says what is there and what is not, and which rules will hold. As
//! long as nothing lets an AI into Mimir, it has nothing to switch: a
//! switch that changes nothing would say something untrue.
//!
//! Like the settings page it sets no background of its own; see there.

use gpui::{
    actions, div, prelude::*, px, rgb, App, Context, Div, EventEmitter, FocusHandle, Focusable,
    KeyBinding, MouseButton, ScrollHandle, Window,
};
use rust_i18n::t;

use crate::settings_page::{hairline, row, section_title, value_row, COLUMN_WIDTH};
use crate::theme::{
    MONO_FONT, PAD, PROSE_FONT, PROSE_HEADING, PROSE_LINE, PROSE_SIZE, ROW_HEIGHT, TEXT,
    TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
};

actions!(
    ai_page,
    [
        /// Goes back to the panes.
        Close
    ]
);

const KEY_CONTEXT: &str = "AiPage";

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Close, Some(KEY_CONTEXT))]);
}

/// What the page says about this run of Mimir; the owner fills it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AiInfo {
    /// Whether the control interface is open in this run. Today that is
    /// the test interface, and only a start switch opens it.
    pub test_interface: bool,
}

/// A level of what an AI may do, as the specification has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub number: u8,
    /// The translation keys of its name and of what it allows.
    pub name: &'static str,
    pub allows: &'static str,
    /// Whether it is on unless the user says otherwise.
    pub on_by_default: bool,
}

/// The four levels, the lowest first.
pub const LEVELS: [Level; 4] = [
    Level {
        number: 1,
        name: "ai.level_read",
        allows: "ai.level_read_allows",
        on_by_default: true,
    },
    Level {
        number: 2,
        name: "ai.level_navigate",
        allows: "ai.level_navigate_allows",
        on_by_default: true,
    },
    Level {
        number: 3,
        name: "ai.level_write",
        allows: "ai.level_write_allows",
        on_by_default: false,
    },
    Level {
        number: 4,
        name: "ai.level_run",
        allows: "ai.level_run_allows",
        on_by_default: false,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiPageEvent {
    /// The user wants back to the panes.
    Closed,
}

pub struct AiPage {
    info: AiInfo,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<AiPageEvent> for AiPage {}

impl AiPage {
    pub fn new(info: AiInfo, cx: &mut Context<Self>) -> Self {
        Self {
            info,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn info(&self) -> AiInfo {
        self.info
    }

    pub fn set_info(&mut self, info: AiInfo, cx: &mut Context<Self>) {
        if self.info != info {
            self.info = info;
            cx.notify();
        }
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AiPageEvent::Closed);
    }

    fn head(cx: &mut Context<Self>) -> Div {
        let title = div()
            .font_family(PROSE_FONT)
            .text_size(px(PROSE_HEADING))
            .line_height(px(ROW_HEIGHT))
            .text_color(rgb(TEXT))
            .child(t!("ai.title").into_owned());
        // The id lets the button repaint when the pointer comes or goes.
        let back = div()
            .id("ai-back")
            .debug_selector(|| "ai-back".into())
            .h(px(ROW_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(|style| style.text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, window, cx| {
                    // Where the keyboard goes from here is up to the owner.
                    window.prevent_default();
                    cx.emit(AiPageEvent::Closed);
                }),
            )
            .child(t!("settings.back").into_owned());
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(PAD))
            .child(title)
            .child(back)
    }

    /// What is there today. Nothing that is not built is said to be there.
    fn state(&self) -> Vec<Div> {
        let not_built = || t!("ai.not_built").into_owned();
        let outside = if self.info.test_interface {
            t!("ai.outside_test").into_owned()
        } else {
            t!("ai.outside_off").into_owned()
        };
        vec![
            value_row(t!("ai.built_in").into_owned(), not_built(), TEXT_FAINT),
            value_row(t!("ai.central_agent").into_owned(), not_built(), TEXT_FAINT),
            value_row(t!("ai.outside").into_owned(), outside, TEXT)
                .debug_selector(|| "ai-outside".into()),
        ]
    }
}

/// One level: its number and name, what it allows, and whether it is on
/// unless the user says otherwise.
fn level_row(level: &Level) -> Div {
    let default = if level.on_by_default {
        t!("ai.default_on").into_owned()
    } else {
        t!("ai.default_off").into_owned()
    };
    let number = level.number;
    let name = format!("{} {}", level.number, t!(level.name));
    let allows = format!("{} ({default})", t!(level.allows));
    row(name, TEXT, allows, TEXT_MUTED).debug_selector(move || format!("ai-level-{number}"))
}

/// A sentence of prose in the column of the page.
fn sentence(text: String) -> Div {
    div()
        .py(px(PAD / 2.))
        .font_family(PROSE_FONT)
        .text_size(px(PROSE_SIZE))
        .line_height(px(PROSE_LINE))
        .child(text)
}

impl Focusable for AiPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AiPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rules = [
            "ai.rule_core",
            "ai.rule_data",
            "ai.rule_isolated",
            "ai.rule_audit",
        ];
        let column = div()
            .max_w(px(COLUMN_WIDTH + 4. * PAD))
            .p(px(2. * PAD))
            .flex()
            .flex_col()
            .child(Self::head(cx))
            .child(section_title(t!("ai.state").into_owned()))
            .children(self.state())
            .child(sentence(t!("ai.state_hint").into_owned()))
            .child(section_title(t!("ai.levels").into_owned()))
            .children(LEVELS.iter().map(level_row))
            .child(hairline())
            .child(section_title(t!("ai.rules").into_owned()))
            .children(
                rules
                    .into_iter()
                    .map(|rule| sentence(t!(rule).into_owned())),
            );
        div()
            .id("ai-page")
            .debug_selector(|| "ai-page".into())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .font_family(MONO_FONT)
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(column)
    }
}
