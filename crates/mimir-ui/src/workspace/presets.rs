//! Applying a settings preset, the window's side (docs/SPEC.md,
//! "Einstellungsvorlagen", "Anwenden"): what the page "Settings" asks goes to
//! the owner of the gate, and the one question before anything opens stands as
//! a bar at the bottom, with every opening on a line of its own.
//!
//! The bar is the one of `confirm_lift` (`asking_bar`: when a yes counts, and
//! that the last line has to have been in view), and there is never more than
//! one of the two. It goes with its time as a no.
//!
//! The gate holds the list, not this window: the ticket names every opening,
//! and what is taken away while the bar stands voids it there.

use gpui::{Context, Div, Window};
use mimir_core::access::{AnswerWay, AskedAbout, PresetNarrowed, PresetNext, PresetOpened, Void};
use rust_i18n::t;

use super::asking_bar::{Asking, Looked, Names};
use super::confirm_lift::LIFT_PATIENCE;
use super::{Workspace, WorkspaceEvent};
use crate::preset_view;
use crate::settings_page::PresetRequest;

/// The question that stands.
pub(super) struct PresetQuestion {
    /// Its number among the bars, and its ticket at the gate.
    id: u64,
    /// What the preset is called.
    name: String,
    about: AskedAbout,
    /// How far the user has got with it: a yes waits for that.
    looked: Looked,
}

impl Workspace {
    /// The page asks something of the gate: passed on to its owner. A question
    /// from before is about something else by now.
    pub(super) fn ask_preset(&mut self, request: &PresetRequest, cx: &mut Context<Self>) {
        self.drop_preset_question(cx);
        cx.emit(WorkspaceEvent::Preset(request.clone()));
    }

    /// What came of the click on "Apply": said on the page, and asked where
    /// something opens.
    pub fn preset_narrowed(&mut self, narrowed: PresetNarrowed, cx: &mut Context<Self>) {
        self.say_of_presets(preset_view::narrowed_text(&narrowed), cx);
        if let PresetNext::Ask(about) = narrowed.next {
            self.ask_to_open(about, cx);
        }
    }

    /// What came of the yes, and why nothing did.
    pub fn preset_opened(
        &mut self,
        opened: &PresetOpened,
        why: Option<&Void>,
        cx: &mut Context<Self>,
    ) {
        self.say_of_presets(preset_view::opened_text(opened, why), cx);
    }

    /// Says what came of something about presets: on the page where it is
    /// open, and as a notice where the user has left it.
    pub fn say_of_presets(&mut self, lines: Vec<String>, cx: &mut Context<Self>) {
        match &self.settings {
            Some((page, _)) => {
                page.update(cx, |page, cx| page.say_of_presets(lines, cx));
            }
            None if lines.is_empty() => {}
            None => self.show_notice(lines.join(" "), cx),
        }
    }

    fn ask_to_open(&mut self, about: AskedAbout, cx: &mut Context<Self>) {
        self.drop_lift(cx);
        self.drop_preset_question(cx);
        self.lifts_asked = self.lifts_asked.wrapping_add(1);
        let id = self.lifts_asked;
        cx.emit(WorkspaceEvent::PresetAsked {
            ticket: id,
            what: about.widenings.clone(),
        });
        let name = match &self.ai_state.presets {
            Some(state) => state.name(&about.id),
            None => about.id.word().to_owned(),
        };
        self.preset_asked = Some(PresetQuestion {
            id,
            name,
            about,
            looked: Looked::default(),
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LIFT_PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .preset_asked
                    .as_ref()
                    .is_some_and(|asked| asked.id == id)
                {
                    this.drop_preset_question(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Takes the bar away without a yes. What got stricter stays.
    pub(super) fn drop_preset_question(&mut self, cx: &mut Context<Self>) {
        if let Some(asked) = self.preset_asked.take() {
            cx.emit(WorkspaceEvent::WideningDropped { ticket: asked.id });
            cx.notify();
        }
    }

    /// What the window asks before a preset opens it, if it asks. For tests.
    pub fn preset_question(&self) -> Option<&AskedAbout> {
        self.preset_asked.as_ref().map(|asked| &asked.about)
    }

    /// The questions of clients changed: what the bar has rested does not
    /// count any more.
    pub(super) fn preset_rests_anew(&mut self) {
        if let Some(asked) = &self.preset_asked {
            asked.looked.rests_anew();
        }
    }

    /// The user's answer. A yes counts only where the bar offers it: rested,
    /// read to its end, and no question of a client standing.
    fn answer_preset(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some(asked) = self.preset_asked.as_ref() else {
            return;
        };
        if !yes {
            self.drop_preset_question(cx);
            return;
        }
        if !self.takes_yes_now(&asked.looked, cx) {
            return;
        }
        if let Some(asked) = self.preset_asked.take() {
            cx.emit(WorkspaceEvent::PresetConfirmed {
                ticket: asked.id,
                way: AnswerWay::Click,
            });
            cx.notify();
        }
    }

    /// The bar with every opening, if one is asked about.
    pub(super) fn preset_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let asked = self.preset_asked.as_ref()?;
        let asking = Asking {
            id: asked.id,
            names: Names {
                bar: "preset-question",
                text: "preset-question-list",
                line: "preset-question",
                no: "preset-keep",
                yes: "preset-confirm",
            },
            asks: t!("preset.confirm", name = asked.name.as_str()).into_owned(),
            entries: preset_view::question_lines(&asked.about.widenings),
            then: Some(t!("preset.confirm_once").into_owned()),
            no: t!("preset.confirm_no").into_owned(),
            yes: t!("preset.confirm_yes").into_owned(),
            answer: |this, yes, cx| this.answer_preset(yes, cx),
        };
        Some(self.asking_bar(asking, &asked.looked, window, cx))
    }
}
