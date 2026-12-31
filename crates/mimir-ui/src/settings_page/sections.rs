//! The sections of the page "Settings", a block each, built from the parts
//! every page shares ([`crate::page_parts`]): a head under its bright rule,
//! what the section is for, and its rows in a ledger.
//!
//! Where the page holds the fact, a section says how it stands: in its
//! head, and in the list of the sections beside the content
//! ([`crate::page_layout::PageLayout::section_marked`]). Five sections do:
//! the preset, what panes run in, the bar of the window, the installed
//! program, and what this run was started with. The others are lists and
//! descriptions and have no state; they get no mark.

use super::*;

impl SettingsPage {
    /// The sections of the page, a block each, and under them the notes
    /// where there is no rail for them. A section with nothing to say is
    /// left out, and so is its mark in the list.
    pub(super) fn section_blocks(
        &mut self,
        step: WidthStep,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut shortcuts = vec![page::section(t!("settings.shortcuts").into_owned())];
        shortcuts.extend(shortcut_rows::shortcut_groups());
        let mut installation = vec![
            page::section(t!("settings.installation").into_owned()),
            page_parts::purpose(t!("settings.installation_about").into_owned()),
        ];
        installation.extend(self.installation());
        installation.extend(self.instance(window, cx));
        let sections = [
            (
                t!("preset.title"),
                self.preset_stands().map(|(status, _)| status),
                self.preset_rows(window, cx),
            ),
            (
                t!("runtime.title"),
                self.runtime_stands().map(|(status, _)| status),
                self.runtime_rows(window, cx),
            ),
            (
                t!("window_bar.title"),
                self.window_bar_stands().map(|(status, _)| status),
                self.window_bar_rows(window, cx),
            ),
            (t!("settings.shortcuts"), None, shortcuts),
            (t!("settings.installation"), None, installation),
            (
                t!("settings.installed"),
                self.installed_status(),
                self.installed_program(),
            ),
            (t!("settings.places"), None, self.places(step, cx)),
            (
                t!("settings.started_with"),
                self.started_stands().map(|(status, _)| status),
                self.started_with(),
            ),
            (t!("settings.closed_messages"), None, closed::rows(cx)),
            (t!("settings.notices"), None, Self::desktop_notices()),
            // What the program is built from, in a few rows; the whole
            // list opens from there.
            (
                t!("settings.built_from"),
                None,
                crate::built_from::summary(self.built_from_button(cx)),
            ),
            // Last, below everything the page says Mimir does.
            (t!("settings.limits"), None, limits::rows()),
        ];
        self.layout.begin();
        let mut blocks = Vec::new();
        for (title, status, mut rows) in sections {
            if rows.is_empty() {
                continue;
            }
            if blocks.is_empty() {
                // The first head stands under the band, with the room its
                // rule needs to stand clear of the band's own line.
                let head = rows.remove(0).mt(m(FIRST_SECTION_GAP));
                rows.insert(0, head);
            }
            let title = title.into_owned();
            self.layout.section_marked(title, blocks.len(), status);
            blocks.push(page_layout::block().flex().flex_col().children(rows));
        }
        if !step.notes_beside() {
            // No room for the rail: the notes are the last block, behind a
            // rule.
            blocks.push(
                page_layout::block()
                    .flex()
                    .flex_col()
                    .child(page::rule().mt(m(2. * PAD)))
                    .child(self.notes().mt(m(PAD)).max_w(m(READING_WIDTH))),
            );
        }
        blocks
    }

    /// The table of what the page says about this installation: the names
    /// of its columns, then a row for each setting.
    fn installation(&self) -> Vec<Div> {
        let drawn = if self.info.software {
            t!("settings.drawn_software").into_owned()
        } else {
            t!("settings.drawn_gpu").into_owned()
        };
        let rendering = match self.info.rendering {
            Rendering::Auto => t!("settings.rendering_auto").into_owned(),
            Rendering::Software => t!("settings.rendering_software").into_owned(),
            Rendering::Gpu => t!("settings.rendering_gpu").into_owned(),
        };
        let persistence = match self.info.persistence {
            Persistence::Tmux => t!("settings.persistence_tmux").into_owned(),
            Persistence::None => t!("settings.persistence_none").into_owned(),
        };
        // A file that is not there steps back, the way an empty list does.
        let (file, file_colour) = match &self.info.file {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("settings.file_missing").into_owned(), TEXT_FAINT),
        };
        let setting = page::column_head(t!("settings.column_setting").into_owned());
        let value = page::column_head(t!("settings.column_value").into_owned());
        let names = names_row()
            .child(page::cell(FIRST_COLUMN).child(setting))
            .child(value);
        vec![
            names,
            value_row(t!("settings.drawn").into_owned(), drawn, TEXT),
            value_row(t!("settings.rendering").into_owned(), rendering, TEXT),
            value_row(t!("settings.persistence").into_owned(), persistence, TEXT),
            value_row(t!("settings.file").into_owned(), file, file_colour)
                .debug_selector(|| "settings-file".into()),
        ]
    }

    /// Which Mimir this is, above everything it keeps: the user's own, or
    /// an instance beside it that shares nothing with it. There the page
    /// offers the one thing that can be brought over.
    fn instance(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let which = match &self.info.instance {
            None => t!("settings.instance_own").into_owned(),
            Some(name) => t!("settings.instance_named", name = name).into_owned(),
        };
        let mut rows = vec![value_row(t!("settings.instance").into_owned(), which, TEXT)
            .debug_selector(|| "settings-instance".into())];
        let Some(from) = &self.info.production else {
            return rows;
        };
        let button = div()
            .id("settings-copy-profiles")
            .debug_selector(|| "settings-copy-profiles".into())
            .track_focus(&self.copy_focus)
            .key_context(COPY_CONTEXT)
            .on_action(cx.listener(Self::press))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(SettingsPageEvent::CopyProfilesRequested);
            }))
            .child(
                div()
                    .min_w_0()
                    .child(t!("settings.copy_profiles_button").into_owned()),
            );
        let focused = self.copy_focus.is_focused(window);
        let button = page::long_button_look(button, Tone::Plain, focused);
        let what = t!(
            "settings.copy_profiles_what",
            place = from.display().to_string()
        )
        .into_owned();
        rows.push(page_parts::ledger(
            div()
                .min_h(m(ROW_HEIGHT))
                .py(m(ROW_INSET))
                .flex()
                .items_start()
                .gap(m(COLUMN_GAP))
                .child(page::cell(FIRST_COLUMN).child(t!("settings.copy_profiles").into_owned()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(m(PAD))
                        .child(page::note(what))
                        .child(button),
                ),
        ));
        rows
    }

    /// How the installed program stands, for the head of its section and
    /// the list of the sections: in place where the running program is the
    /// installed one and every installed file is as it was installed; to
    /// be looked at where something differs or the manifest was not used;
    /// missing where nothing is installed or the running program could not
    /// be compared. Nothing while it is compared, and where nobody said
    /// where to look.
    fn installed_status(&self) -> Option<Status> {
        self.info.installation.as_ref()?;
        Some(match self.installed.as_ref()? {
            Installed::Nothing => Status::Missing,
            Installed::Unreadable(_) => Status::Risky,
            Installed::Here(found) => {
                let mut files = found.files.iter();
                if files.all(|file| file.state == FileState::Fits) {
                    running_status(found.running)
                } else {
                    Status::Risky
                }
            }
        })
    }

    /// The section about the installed program: whether it is the one that
    /// runs, its commit and its time, and each installed file with whether
    /// it is still as it was installed. Nothing if the owner did not say
    /// where to look.
    fn installed_program(&self) -> Vec<Div> {
        if self.info.installation.is_none() {
            return Vec::new();
        }
        // What is missing or to be looked at never stands as a bare mark:
        // the head says it in the word of the legend, the row under it why.
        let stands = self.installed_status().map(page_parts::head_standing);
        let title = page_parts::section_head(t!("settings.installed").into_owned(), stands)
            .debug_selector(|| "settings-installed".into());
        let about = page_parts::purpose(t!("settings.installed_about").into_owned());
        // The value keeps the colour it had; the mark says the same by its
        // shape, and what is to be looked at is set in bold.
        let state = |status: Option<Status>, value: String, colour: u32| {
            let value = match status {
                Some(status) => page_parts::standing(status, value),
                None => div().child(value),
            };
            entry_row(
                t!("settings.installed_running").into_owned(),
                value.text_color(rgb(colour)),
            )
            .debug_selector(|| "settings-installed-state".into())
        };
        let found = match &self.installed {
            None => {
                let looking = t!("settings.installed_looking").into_owned();
                return vec![title, about, state(None, looking, TEXT_FAINT)];
            }
            Some(Installed::Nothing) => {
                let nothing = t!("settings.installed_nothing").into_owned();
                let row = state(Some(Status::Missing), nothing, TEXT_FAINT);
                return vec![title, about, row];
            }
            Some(Installed::Unreadable(problem)) => {
                let key = manifest_problem_key(*problem);
                let key = key.as_str();
                let reason = t!(key).into_owned();
                let unreadable = t!("settings.installed_unreadable", reason = reason).into_owned();
                return vec![title, about, state(Some(Status::Risky), unreadable, TEXT)];
            }
            Some(Installed::Here(found)) => found,
        };
        let millis = found.installed_at.saturating_mul(1000);
        let time = format!("{} {} UTC", utc_day(millis), utc_time(millis));
        let running = t!(running_key(found.running)).into_owned();
        let mut rows = vec![
            title,
            about,
            state(Some(running_status(found.running)), running, TEXT),
            value_row(
                t!("settings.installed_commit").into_owned(),
                found.commit.clone(),
                TEXT,
            )
            .debug_selector(|| "settings-installed-commit".into()),
            value_row(t!("settings.installed_time").into_owned(), time, TEXT)
                .debug_selector(|| "settings-installed-time".into()),
        ];
        for (index, file) in found.files.iter().enumerate() {
            let state = t!(file_state_key(file.state)).into_owned();
            rows.push(
                value_row(state, file.path.display().to_string(), TEXT)
                    .debug_selector(move || format!("settings-installed-file-{index}")),
            );
        }
        rows
    }

    /// The section that lists every place where Mimir keeps something: what
    /// is kept, and where. Nothing if no place is known. Of what is kept
    /// what matters stands there; one button shows all of them whole.
    fn places(&self, step: WidthStep, cx: &mut Context<Self>) -> Vec<Div> {
        if self.info.places.is_empty() {
            return Vec::new();
        }
        let whole = self.layout.is_open(PLACES_MORE);
        let title = page::section(t!("settings.places").into_owned());
        let about = page_parts::purpose(t!("settings.places_about").into_owned());
        let more = page_layout::more_button(PLACES_MORE, whole, cx);
        let mut children = vec![title, about, div().pb(m(PAD)).flex().child(more)];
        // Where the cells stand one under the other there is no column to
        // name.
        if step.cells_beside() {
            let what_name = page::column_head(t!("settings.column_what").into_owned());
            let where_name = page::column_head(t!("settings.column_where").into_owned());
            children.push(
                names_row()
                    .mb(m(PAD))
                    .child(what_cell().child(what_name))
                    .child(where_cell().child(where_name)),
            );
        }
        let mut entries = page_layout::entries();
        for (index, place) in self.info.places.iter().enumerate() {
            let text = t!(place_key(place.kind));
            let short = page_layout::in_short(&text).filter(|_| !whole);
            let what = short.unwrap_or_else(|| page_layout::whole(&text));
            let path = div().child(place.path.display().to_string());
            entries = entries.child(
                place_entry(step, what, path)
                    .debug_selector(move || format!("settings-place-{index}")),
            );
        }
        children.push(entries.children(self.keyring_row(step)));
        children
    }

    /// The row of the system's keyring below the places: what Mimir keeps
    /// there in general, and beside it what it holds there right now, one
    /// line an entry. Nothing until the owner said it.
    fn keyring_row(&self, step: WidthStep) -> Option<Div> {
        let held = self.keyring.as_ref()?;
        let what = t!("settings.place_keyring").into_owned();
        let lines: Vec<String> = match held {
            KeyringHeld::Absent => vec![t!("settings.keyring_absent").into_owned()],
            KeyringHeld::Unreachable => vec![t!("settings.keyring_unreachable").into_owned()],
            KeyringHeld::Refused(line) => vec![line.clone()],
            KeyringHeld::Entries { by, entries } => {
                let mut lines: Vec<String> = by.iter().cloned().collect();
                if entries.is_empty() {
                    lines.push(t!("settings.keyring_empty").into_owned());
                }
                lines.extend(entries.iter().cloned());
                lines
            }
        };
        let held = div()
            .flex()
            .flex_col()
            .children(lines.into_iter().map(|line| div().child(line)));
        Some(place_entry(step, what, held).debug_selector(|| "settings-keyring-held".into()))
    }

    /// How what this run was started with stands: to be looked at where a
    /// row is one the user should see, with the names of those rows, so
    /// that the mark says where to look. The names are labels of the page
    /// and names of variables from Mimir's own list, never a value. No mark
    /// otherwise: the section then says nothing that asks for a look.
    fn started_stands(&self) -> Option<(Status, String)> {
        use crate::started_with::Standing;
        let mut names: Vec<String> = Vec::new();
        for row in crate::started_with::rows(&self.info.started_with) {
            if row.standing == Standing::Warning && !names.contains(&row.name) {
                names.push(row.name);
            }
        }
        let warns = !names.is_empty();
        warns.then(|| (Status::Risky, names.join(", ")))
    }

    /// The section "What this run was started with"
    /// ([`crate::started_with::rows`]): a name and what stands beside it,
    /// row by row. What the user should see stands out, by its colour as
    /// before and now by the mark of what is to be looked at as well; what
    /// is not there steps back.
    fn started_with(&self) -> Vec<Div> {
        use crate::started_with::Standing;
        let stands = self.started_stands();
        let title = page_parts::section_head(t!("settings.started_with").into_owned(), stands)
            .debug_selector(|| "settings-started-with".into());
        let about = page_parts::purpose(t!("settings.started_with_about").into_owned());
        let rows = crate::started_with::rows(&self.info.started_with);
        let rows = rows.into_iter().enumerate().map(|(index, row)| {
            let row = match row.standing {
                Standing::Plain => value_row(row.name, row.value, TEXT),
                Standing::Absent => value_row(row.name, row.value, TEXT_FAINT),
                // The mark has the colour of the words here: this warning
                // had that colour before it had a mark.
                Standing::Warning => entry_row(
                    row.name,
                    page_parts::standing_in(Status::Risky, row.value, crate::theme::WAITING),
                ),
            };
            row.debug_selector(move || format!("settings-started-{index}"))
        });
        [title, about].into_iter().chain(rows).collect()
    }

    /// The section about desktop notices: when one is shown, what it says,
    /// where it goes and what is never in it. Read only: it describes what
    /// [`crate::desktop_notice`] does.
    fn desktop_notices() -> Vec<Div> {
        let row = |name: &str, value: &str, selector: &'static str| {
            value_row(t!(name).into_owned(), t!(value).into_owned(), TEXT)
                .debug_selector(move || selector.into())
        };
        vec![
            page::section(t!("settings.notices").into_owned())
                .debug_selector(|| "settings-notices".into()),
            page_parts::purpose(t!("settings.notices_about").into_owned()),
            row(
                "settings.notices_when",
                "settings.notices_when_value",
                "settings-notices-when",
            ),
            row(
                "settings.notices_what",
                "settings.notices_what_value",
                "settings-notices-what",
            ),
            row(
                "settings.notices_where",
                "settings.notices_where_value",
                "settings-notices-where",
            ),
            row(
                "settings.notices_never",
                "settings.notices_never_value",
                "settings-notices-never",
            ),
        ]
    }
}

/// How the running program stands beside the installed one: in place where
/// it is the installed one; to be looked at where its content is another or
/// it was started from another place; missing where the two could not be
/// compared.
fn running_status(running: RunningProgram) -> Status {
    match running {
        RunningProgram::Installed => Status::On,
        RunningProgram::OtherContent | RunningProgram::Elsewhere => Status::Risky,
        RunningProgram::Unknown => Status::Missing,
    }
}

/// The cell that says what is kept at a place. It takes the room the
/// column of the paths leaves.
fn what_cell() -> Div {
    div().flex_1().min_w_0()
}

/// The cell of the path of a place. It is as wide in every row, whatever
/// stands in it, so the paths start at one edge.
fn where_cell() -> Div {
    div().w(m(WHERE_COLUMN)).flex_none().min_w_0()
}

/// A place: what is kept there in the typeface of prose, and beside it
/// where that is. On a narrow page the path stands first, as the name of
/// the entry, and what is kept there under it.
fn place_entry(step: WidthStep, what: String, path: Div) -> Div {
    let what = page::note(what);
    if step.cells_beside() {
        div()
            .min_h(m(ROW_HEIGHT))
            .flex()
            .items_start()
            .gap(m(COLUMN_GAP))
            .child(what_cell().child(what))
            .child(where_cell().text_color(rgb(TEXT)).child(path))
    } else {
        div()
            .flex()
            .flex_col()
            .gap(m(LINE_GAP))
            .child(div().min_w_0().text_color(rgb(TEXT)).child(path))
            .child(what)
    }
}
